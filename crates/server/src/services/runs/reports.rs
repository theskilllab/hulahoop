//! What screens and the person tools read about runs: lists with the
//! agent's name beside each run, sums over a task's runs, a run's events.

use super::archive::to_run_event;
use super::RunService;
use crate::model::Run;
use anyhow::Result;
use async_graphql::SimpleObject;
use chrono::{DateTime, Utc};
use sqlx::{AssertSqlSafe, FromRow, QueryBuilder, Sqlite};
use uuid::Uuid;

/// How many events `events_after` returns at most.
const EVENTS_PAGE: usize = 500;

/// One event of a run's stream.
#[derive(SimpleObject, FromRow)]
pub struct RunEvent {
    pub id: Uuid,
    pub run_id: Uuid,
    pub seq: i64,
    pub kind: String,
    pub payload: String,
    pub created_at: DateTime<Utc>,
}

/// A run as a person lists it: its id, its agent's name, status, attempt,
/// when it started and finished as stored, its summary and its error.
pub type Listed = (
    Uuid,
    Option<String>,
    String,
    i64,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

/// A run that ended: its id, its task's key, its agent's name, status,
/// error, and when it finished, as stored.
pub type Ended = (
    Uuid,
    String,
    Option<String>,
    String,
    Option<String>,
    Option<String>,
);

/// Sums over a task's runs: how many, how many failed, model turns, tool
/// calls, tokens in and out together, the API-equivalent cost in dollars,
/// and the minutes finished runs were active.
pub type Sums = (i64, i64, i64, i64, i64, f64, f64);

/// A task's id followed by its [`Sums`], as one row of a grouped query.
type SumsRow = (Uuid, i64, i64, i64, i64, i64, f64, f64);

/// The columns of [`Sums`], in its order. A run that never reported a metric
/// adds nothing.
const SUMS: &str = "count(*),
    coalesce(sum(status = 'failed'), 0),
    coalesce(sum(model_turns), 0),
    coalesce(sum(tool_calls), 0),
    coalesce(sum(tokens_in + tokens_out), 0),
    coalesce(sum(api_equivalent_usd), 0.0),
    coalesce(sum(case when started_at is not null and finished_at is not null
                      then (julianday(finished_at) - julianday(started_at)) * 1440.0
                 end), 0.0)";

impl RunService<'_> {
    /// The newest `limit` runs across a workspace.
    pub async fn recent_in_workspace(&self, workspace_id: Uuid, limit: i32) -> Result<Vec<Run>> {
        Ok(sqlx::query_as::<_, Run>(
            "select r.* from runs r join issues i on i.id = r.issue_id
             where i.workspace_id = ? order by r.created_at desc limit ?",
        )
        .bind(workspace_id)
        .bind(limit)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// Up to 500 events of a run after `seq`, in order, from the table or
    /// from the run's archive once they have moved there.
    pub async fn events_after(&self, id: Uuid, seq: i64) -> Result<Vec<RunEvent>> {
        let rows = sqlx::query_as::<_, RunEvent>(
            "select id, run_id, seq, kind, payload, created_at from run_events
             where run_id = ? and seq > ? order by seq limit ?",
        )
        .bind(id)
        .bind(seq)
        .bind(EVENTS_PAGE as i64)
        .fetch_all(&self.db.pool)
        .await?;
        let Some(events) = self.archived_events(id).await? else {
            return Ok(rows);
        };
        Ok(events
            .into_iter()
            .filter(|event| event.seq > seq)
            .take(EVENTS_PAGE)
            .map(|event| to_run_event(id, event))
            .collect())
    }

    /// The sums over a task's runs. A run that never reported a metric adds
    /// nothing.
    pub async fn sums_of_issue(&self, issue_id: Uuid) -> Result<Sums> {
        Ok(sqlx::query_as(AssertSqlSafe(format!(
            "select {SUMS} from runs where issue_id = ?"
        )))
        .bind(issue_id)
        .fetch_one(&self.db.pool)
        .await?)
    }

    /// The sums over the runs of each of `ids` that has any, in one query. A
    /// task without runs has no entry.
    pub async fn sums_by_issue(&self, ids: &[Uuid]) -> Result<Vec<(Uuid, Sums)>> {
        if ids.is_empty() {
            return Ok(vec![]);
        }
        let mut query: QueryBuilder<Sqlite> = QueryBuilder::new(format!(
            "select issue_id, {SUMS} from runs where issue_id in ("
        ));
        let mut list = query.separated(", ");
        for id in ids {
            list.push_bind(*id);
        }
        query.push(") group by issue_id");
        let rows: Vec<SumsRow> = query.build_query_as().fetch_all(&self.db.pool).await?;
        Ok(rows
            .into_iter()
            .map(|(id, a, b, c, d, e, f, g)| (id, (a, b, c, d, e, f, g)))
            .collect())
    }

    /// Every run of `parent`'s sub-tasks, newest first.
    pub async fn of_sub_tasks(&self, parent: Uuid) -> Result<Vec<Run>> {
        Ok(sqlx::query_as::<_, Run>(
            "select r.* from runs r join issue_links l on l.issue_id = r.issue_id
              where l.linked_id = ? and l.kind = 'part_of'
              order by r.created_at desc, r.id desc",
        )
        .bind(parent)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// A task's runs with their agents' names, newest first.
    pub async fn listed_of_issue(&self, issue_id: Uuid) -> Result<Vec<Listed>> {
        Ok(sqlx::query_as(
            "select r.id, a.name, r.status, r.attempt, r.started_at, r.finished_at, r.summary, r.error
               from runs r left join agents a on a.id = r.agent_id
              where r.issue_id = ? order by r.created_at desc, r.id desc",
        )
        .bind(issue_id)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// A task's queued or running runs, newest first, each with its agent's
    /// name.
    pub async fn live_with_agents(&self, issue_id: Uuid) -> Result<Vec<(Uuid, Option<String>)>> {
        Ok(sqlx::query_as(
            "select r.id, a.name from runs r left join agents a on a.id = r.agent_id
              where r.issue_id = ? and r.status in ('queued', 'running')
              order by r.created_at desc, r.id desc",
        )
        .bind(issue_id)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// The agent and status of a task's newest run.
    pub async fn newest_agent_and_status(&self, issue_id: Uuid) -> Result<Option<(Uuid, String)>> {
        Ok(sqlx::query_as(
            "select agent_id, status from runs where issue_id = ?
              order by created_at desc, id desc limit 1",
        )
        .bind(issue_id)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// The first `limit` runs in a workspace that ended after `since`,
    /// oldest first.
    pub async fn ended_since(
        &self,
        workspace_id: Uuid,
        since: &str,
        limit: i64,
    ) -> Result<Vec<Ended>> {
        Ok(sqlx::query_as(
            "select r.id, i.issue_key, a.name, r.status, r.error, r.finished_at
               from runs r join issues i on i.id = r.issue_id
               left join agents a on a.id = r.agent_id
              where i.workspace_id = ?
                and r.status in ('succeeded', 'failed', 'timed_out', 'cancelled')
                and julianday(r.finished_at) > julianday(?)
              order by julianday(r.finished_at), r.id limit ?",
        )
        .bind(workspace_id)
        .bind(since)
        .bind(limit)
        .fetch_all(&self.db.pool)
        .await?)
    }
}

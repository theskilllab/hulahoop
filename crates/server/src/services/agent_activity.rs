//! An agent's activity log: a time and a sentence per step of its turns,
//! worded from rows Hulahoop already keeps (runs, the agent's comments and
//! the finished `open_pr` jobs). Nothing is written for it.

mod words;

use crate::db::Db;
use anyhow::Result;
use async_graphql::SimpleObject;
use chrono::{DateTime, Utc};
use sqlx::{FromRow, QueryBuilder, Sqlite};
use std::collections::HashMap;
use uuid::Uuid;
use words::{AgentNote, RunFacts};

/// The most lines one call reads.
const MAX_LIMIT: i64 = 200;

/// One line of an agent's activity log.
#[derive(Debug, Clone, PartialEq, SimpleObject)]
pub struct ActivityLine {
    /// `<run id>:start`, `<run id>:end` or `pull:<job id>`.
    pub id: String,
    pub at: DateTime<Utc>,
    /// picked_up, pull_request, finished, asked, failed, timed_out or stopped.
    pub kind: String,
    pub text: String,
    /// True for a failed or timed-out turn's line.
    pub failed: bool,
    pub run_id: Uuid,
    /// The run's status now; the transcript needs it.
    pub run_status: String,
    pub issue_key: String,
}

/// One page of the log, newest first, and whether older lines exist.
#[derive(Debug, Clone, PartialEq, SimpleObject)]
#[graphql(name = "AgentActivity")]
pub struct ActivityPage {
    pub lines: Vec<ActivityLine>,
    pub more: bool,
}

/// A moment of a turn that gives a line: its start, its end or a push of
/// its head to a pull request.
#[derive(Debug, FromRow)]
struct Moment {
    arm: String,
    at: DateTime<Utc>,
    run_id: Uuid,
    job_id: Option<Uuid>,
    pr_number: Option<i64>,
    first: bool,
}

/// The agent's started runs in its workspace, then one row per moment. A
/// pull request belongs to the agent whose run's head was pushed; the job
/// names that run by its hyphenated id, `runs.id` is the 16 bytes.
const MOMENTS: &str = "
with mine as (
  select r.id, r.issue_id, r.started_at, r.finished_at, r.status
    from runs r join issues i on i.id = r.issue_id join agents a on a.id = r.agent_id
   where r.agent_id = ?1 and a.workspace_id = ?2 and i.workspace_id = ?2
     and r.started_at is not null
), moments as (
  select 'start' as arm, started_at as at, id as run_id, null as job_id,
         null as pr_number, 0 as first, hex(id) || ':start' as tie
    from mine
  union all
  select 'end', finished_at, id, null, null, 0, hex(id) || ':end'
    from mine
   where finished_at is not null
     and status in ('succeeded', 'failed', 'timed_out', 'cancelled')
  union all
  select 'pull', j.finished_at, m.id, j.id, json_extract(j.result, '$.pr_number'),
         not exists (
           select 1 from runner_jobs e
            where e.issue_id = j.issue_id and e.kind = 'open_pr' and e.status = 'succeeded'
              and json_extract(e.result, '$.pr_number') = json_extract(j.result, '$.pr_number')
              and julianday(e.finished_at) < julianday(j.finished_at)),
         'pull:' || hex(j.id)
    from runner_jobs j
    join mine m on m.issue_id = j.issue_id
     and lower(hex(m.id)) = replace(lower(json_extract(j.payload, '$.run_id')), '-', '')
   where j.kind = 'open_pr' and j.status = 'succeeded' and j.finished_at is not null
     and json_extract(j.result, '$.pr_number') is not null
)
select arm, at, run_id, job_id, pr_number, first from moments
 where ?3 is null or julianday(at) < julianday(?3)
 order by julianday(at) desc, tie desc
 limit ?4";

/// Reads an agent's activity log.
pub struct AgentActivityService<'a> {
    db: &'a Db,
}

impl<'a> AgentActivityService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// The agent's lines older than `before`, newest first, at most `limit`
    /// (clamped to 1..=200). An agent outside `workspace_id` gives nothing.
    pub async fn page(
        &self,
        workspace_id: Uuid,
        agent_id: Uuid,
        before: Option<DateTime<Utc>>,
        limit: i64,
    ) -> Result<ActivityPage> {
        let limit = limit.clamp(1, MAX_LIMIT);
        let mut moments: Vec<Moment> = sqlx::query_as(MOMENTS)
            .bind(agent_id)
            .bind(workspace_id)
            .bind(before.map(|at| at.to_rfc3339()))
            .bind(limit + 1)
            .fetch_all(&self.db.pool)
            .await?;
        let more = moments.len() as i64 > limit;
        moments.truncate(limit as usize);
        let mut run_ids: Vec<Uuid> = moments.iter().map(|moment| moment.run_id).collect();
        run_ids.sort();
        run_ids.dedup();
        let runs = self.runs(&run_ids).await?;
        let notes = self.notes(&run_ids).await?;
        let lines = moments
            .iter()
            .filter_map(|moment| line(moment, runs.get(&moment.run_id)?, &notes))
            .collect();
        Ok(ActivityPage { lines, more })
    }

    /// The facts of the page's runs, by id.
    async fn runs(&self, ids: &[Uuid]) -> Result<HashMap<Uuid, RunFacts>> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let mut query = QueryBuilder::<Sqlite>::new(
            "select r.id, r.status, r.summary, r.error, r.failure_category, r.additions,
                    r.deletions, i.issue_key, i.title
               from runs r join issues i on i.id = r.issue_id where r.id in ",
        );
        push_ids(&mut query, ids);
        let rows: Vec<RunFacts> = query.build_query_as().fetch_all(&self.db.pool).await?;
        Ok(rows.into_iter().map(|run| (run.id, run)).collect())
    }

    /// The agent comments of the page's runs, oldest first.
    async fn notes(&self, ids: &[Uuid]) -> Result<Vec<AgentNote>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut query = QueryBuilder::<Sqlite>::new(
            "select run_id, pinned, body from comments
              where author_type = 'agent' and replies_to_comment_id is null and run_id in ",
        );
        push_ids(&mut query, ids);
        query.push(" order by julianday(created_at), rowid");
        Ok(query.build_query_as().fetch_all(&self.db.pool).await?)
    }
}

/// Appends `(?, ?, …)` bound to `ids`.
fn push_ids(query: &mut QueryBuilder<'_, Sqlite>, ids: &[Uuid]) {
    query.push("(");
    let mut list = query.separated(", ");
    for id in ids {
        list.push_bind(*id);
    }
    list.push_unseparated(")");
}

/// The line a moment gives; `None` when its run's state gives none.
fn line(moment: &Moment, run: &RunFacts, notes: &[AgentNote]) -> Option<ActivityLine> {
    let (id, kind, text, failed) = match (moment.arm.as_str(), moment.job_id) {
        ("start", _) => (
            format!("{}:start", run.id),
            "picked_up",
            words::picked_up(run),
            false,
        ),
        ("pull", Some(job)) => (
            format!("pull:{job}"),
            "pull_request",
            words::pull_request(moment.pr_number?, moment.first, run),
            false,
        ),
        ("end", _) => {
            let mine: Vec<&AgentNote> = notes.iter().filter(|n| n.run_id == run.id).collect();
            let ending = words::ending(run, &mine)?;
            (
                format!("{}:end", run.id),
                ending.kind,
                ending.text,
                ending.failed,
            )
        }
        _ => return None,
    };
    Some(ActivityLine {
        id,
        at: moment.at,
        kind: kind.to_string(),
        text,
        failed,
        run_id: run.id,
        run_status: run.status.clone(),
        issue_key: run.issue_key.clone(),
    })
}

#[cfg(test)]
mod tests;

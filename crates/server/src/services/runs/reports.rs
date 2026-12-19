//! What screens and the person tools read about runs: lists with the
//! agent's name beside each run, and a run's events.

use super::archive::to_run_event;
use super::rows::julianday;
use super::RunService;
use crate::model::Run;
use crate::services::stored::row_limit;
use anyhow::Result;
use async_graphql::SimpleObject;
use chrono::{DateTime, Utc};
use hulahoop_entity::prelude::{IssueLinks, RunEvents, Runs};
use hulahoop_entity::runs::{Column, Relation};
use hulahoop_entity::{agents, issue_links, issues, run_events};
use sea_orm::sea_query::{Expr, ExprTrait, Order};
use sea_orm::{
    ColumnTrait, EntityTrait, JoinType, QueryFilter, QueryOrder, QuerySelect, RelationTrait,
};
use uuid::Uuid;

/// How many events `events_after` returns at most.
const EVENTS_PAGE: usize = 500;

/// One event of a run's stream.
#[derive(SimpleObject)]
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

impl RunService<'_> {
    /// The newest `limit` runs across a workspace.
    pub async fn recent_in_workspace(&self, workspace_id: Uuid, limit: i32) -> Result<Vec<Run>> {
        let rows = Runs::find()
            .join(JoinType::InnerJoin, Relation::Issues.def())
            .filter(issues::Column::WorkspaceId.eq(workspace_id))
            .order_by_desc(Column::CreatedAt)
            .limit(row_limit(i64::from(limit)))
            .all(&self.db.orm)
            .await?;
        rows.into_iter().map(Run::try_from).collect()
    }

    /// Up to 500 events of a run after `seq`, in order, from the table or
    /// from the run's archive once they have moved there.
    pub async fn events_after(&self, id: Uuid, seq: i64) -> Result<Vec<RunEvent>> {
        let rows = RunEvents::find()
            .filter(run_events::Column::RunId.eq(id))
            .filter(run_events::Column::Seq.gt(seq))
            .order_by_asc(run_events::Column::Seq)
            .limit(EVENTS_PAGE as u64)
            .all(&self.db.orm)
            .await?;
        let Some(events) = self.archived_events(id).await? else {
            return rows.into_iter().map(RunEvent::try_from).collect();
        };
        Ok(events
            .into_iter()
            .filter(|event| event.seq > seq)
            .take(EVENTS_PAGE)
            .map(|event| to_run_event(id, event))
            .collect())
    }

    /// Every run of `parent`'s sub-tasks, newest first.
    pub async fn of_sub_tasks(&self, parent: Uuid) -> Result<Vec<Run>> {
        // A run's task has no foreign key into issue_links, so the schema
        // gives no relation.
        let link = Runs::belongs_to(IssueLinks)
            .from(Column::IssueId)
            .to(issue_links::Column::IssueId);
        let rows = Runs::find()
            .join(JoinType::InnerJoin, link.into())
            .filter(issue_links::Column::LinkedId.eq(parent))
            .filter(issue_links::Column::Kind.eq("part_of"))
            .order_by_desc(Column::CreatedAt)
            .order_by_desc(Column::Id)
            .all(&self.db.orm)
            .await?;
        rows.into_iter().map(Run::try_from).collect()
    }

    /// A task's runs with their agents' names, newest first.
    pub async fn listed_of_issue(&self, issue_id: Uuid) -> Result<Vec<Listed>> {
        Ok(Runs::find()
            .select_only()
            .column(Column::Id)
            .column(agents::Column::Name)
            .column(Column::Status)
            .column(Column::Attempt)
            .column(Column::StartedAt)
            .column(Column::FinishedAt)
            .column(Column::Summary)
            .column(Column::Error)
            .join(JoinType::LeftJoin, Relation::Agents.def())
            .filter(Column::IssueId.eq(issue_id))
            .order_by_desc(Column::CreatedAt)
            .order_by_desc(Column::Id)
            .into_tuple()
            .all(&self.db.orm)
            .await?)
    }

    /// A task's queued or running runs, newest first, each with its agent's
    /// name.
    pub async fn live_with_agents(&self, issue_id: Uuid) -> Result<Vec<(Uuid, Option<String>)>> {
        Ok(Runs::find()
            .select_only()
            .column(Column::Id)
            .column(agents::Column::Name)
            .join(JoinType::LeftJoin, Relation::Agents.def())
            .filter(Column::IssueId.eq(issue_id))
            .filter(Column::Status.is_in(["queued", "running"]))
            .order_by_desc(Column::CreatedAt)
            .order_by_desc(Column::Id)
            .into_tuple()
            .all(&self.db.orm)
            .await?)
    }

    /// The agent and status of a task's newest run.
    pub async fn newest_agent_and_status(&self, issue_id: Uuid) -> Result<Option<(Uuid, String)>> {
        Ok(Runs::find()
            .select_only()
            .column(Column::AgentId)
            .column(Column::Status)
            .filter(Column::IssueId.eq(issue_id))
            .order_by_desc(Column::CreatedAt)
            .order_by_desc(Column::Id)
            .into_tuple()
            .one(&self.db.orm)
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
        let finished = julianday(Expr::col((Runs, Column::FinishedAt)));
        Ok(Runs::find()
            .select_only()
            .column(Column::Id)
            .column(issues::Column::IssueKey)
            .column(agents::Column::Name)
            .column(Column::Status)
            .column(Column::Error)
            .column(Column::FinishedAt)
            .join(JoinType::InnerJoin, Relation::Issues.def())
            .join(JoinType::LeftJoin, Relation::Agents.def())
            .filter(issues::Column::WorkspaceId.eq(workspace_id))
            .filter(Column::Status.is_in(["succeeded", "failed", "timed_out", "cancelled"]))
            .filter(finished.clone().gt(julianday(Expr::val(since))))
            .order_by(finished, Order::Asc)
            .order_by_asc(Column::Id)
            .limit(row_limit(limit))
            .into_tuple()
            .all(&self.db.orm)
            .await?)
    }
}

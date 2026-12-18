//! Tasks an agent proposed: follow-ups, bugs it noticed, debt. A proposal is
//! not a task. It waits apart from the board until a person accepts it, which
//! files a task, or dismisses it.
//!
//! This is storage. What accepting one does is decided in `proposals.rs`.

use crate::db::{now_rfc3339, Db};
use crate::services::stored::row_limit;
use anyhow::{anyhow, Result};
use chrono::{DateTime, Utc};
use hulahoop_entity::prelude::{Agents, TaskProposals};
use hulahoop_entity::task_proposals::{ActiveModel, Column, Relation};
use hulahoop_entity::{agents, issues};
use rows::ListedRow;
use sea_orm::sea_query::{Alias, Expr, ExprTrait, Func, SimpleExpr};
use sea_orm::ActiveValue::Set;
use sea_orm::{
    ColumnTrait, EntityTrait, JoinType, PaginatorTrait, QueryFilter, QueryOrder, QuerySelect,
    RelationTrait, Select,
};
use serde::Serialize;
use uuid::Uuid;

mod rows;

/// The states a proposal is in: waiting, turned into a task, or turned down.
pub const STATES: [&str; 3] = ["open", "accepted", "dismissed"];

/// One proposed task, with where it came from.
#[derive(Debug, Clone, Serialize)]
pub struct TaskProposal {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub project_id: Option<Uuid>,
    /// The task the agent was working on when it proposed this.
    pub issue_id: Option<Uuid>,
    pub run_id: Option<Uuid>,
    pub agent_id: Option<Uuid>,
    pub title: String,
    pub body: String,
    pub reason: String,
    pub state: String,
    /// The task an accepted proposal became.
    pub task_id: Option<Uuid>,
    pub decided_by: Option<Uuid>,
    pub decided_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

/// A proposal with the names a person reads it by: its agent's, and the key
/// and title of the task it came from and of the task it became.
#[derive(Debug, Clone)]
pub struct Listed {
    pub proposal: TaskProposal,
    pub proposed_by: Option<String>,
    pub from_key: Option<String>,
    pub from_title: Option<String>,
    pub task_key: Option<String>,
    pub task_title: Option<String>,
}

/// The read behind `Listed`, read with `.into_model::<ListedRow>()`: one
/// query, so a list of dozens costs no lookups per row. The issues table is
/// joined twice, as `f` for the task it came from and `t` for the task it
/// became.
fn listed() -> Select<TaskProposals> {
    // No foreign key from agent_id, so the schema gives no relation.
    let agent = TaskProposals::belongs_to(Agents)
        .from(Column::AgentId)
        .to(agents::Column::Id);
    let (from, task) = (Alias::new("f"), Alias::new("t"));
    TaskProposals::find()
        .join(JoinType::LeftJoin, agent.into())
        .join_as(JoinType::LeftJoin, Relation::Issues1.def(), from.clone())
        .join_as(JoinType::LeftJoin, Relation::Issues2.def(), task.clone())
        .column_as(agents::Column::Name, "proposed_by")
        .column_as(
            Expr::col((from.clone(), issues::Column::IssueKey)),
            "from_key",
        )
        .column_as(Expr::col((from, issues::Column::Title)), "from_title")
        .column_as(
            Expr::col((task.clone(), issues::Column::IssueKey)),
            "task_key",
        )
        .column_as(Expr::col((task, issues::Column::Title)), "task_title")
}

/// A proposal's project, or no project for `None`.
fn in_project(project: Option<Uuid>) -> SimpleExpr {
    match project {
        Some(id) => Column::ProjectId.eq(id),
        None => Column::ProjectId.is_null(),
    }
}

/// A proposal to file.
pub struct NewTaskProposal<'a> {
    pub workspace_id: Uuid,
    pub project_id: Option<Uuid>,
    pub issue_id: Uuid,
    pub run_id: Uuid,
    pub agent_id: Uuid,
    pub title: &'a str,
    pub body: &'a str,
    pub reason: &'a str,
}

/// Reads and writes of proposals. It holds the database.
pub struct TaskProposalService<'a> {
    db: &'a Db,
}

impl<'a> TaskProposalService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// One proposal, or `None` when there is no such proposal.
    pub async fn find(&self, id: Uuid) -> Result<Option<TaskProposal>> {
        TaskProposals::find_by_id(id)
            .one(&self.db.orm)
            .await?
            .map(TaskProposal::try_from)
            .transpose()
    }

    /// One proposal. An error when there is no such proposal.
    pub async fn get(&self, id: Uuid) -> Result<TaskProposal> {
        self.find(id)
            .await?
            .ok_or_else(|| anyhow!("no such proposal: {id}"))
    }

    /// A workspace's proposals in one state, newest first.
    pub async fn list(&self, workspace_id: Uuid, state: &str) -> Result<Vec<TaskProposal>> {
        TaskProposals::find()
            .filter(Column::WorkspaceId.eq(workspace_id))
            .filter(Column::State.eq(state))
            .order_by_desc(Column::CreatedAt)
            .order_by_desc(Column::Id)
            .all(&self.db.orm)
            .await?
            .into_iter()
            .map(TaskProposal::try_from)
            .collect()
    }

    /// A workspace's proposals in one state, newest first, with the names
    /// they are read by.
    pub async fn listed(&self, workspace_id: Uuid, state: &str) -> Result<Vec<Listed>> {
        let rows = listed()
            .filter(Column::WorkspaceId.eq(workspace_id))
            .filter(Column::State.eq(state))
            .order_by_desc(Column::CreatedAt)
            .order_by_desc(Column::Id)
            .into_model::<ListedRow>()
            .all(&self.db.orm)
            .await?;
        rows.into_iter().map(Listed::try_from).collect()
    }

    /// The proposal a task was filed from, or `None` for a task no proposal
    /// became.
    pub async fn of_task(&self, task_id: Uuid) -> Result<Option<Listed>> {
        listed()
            .filter(Column::TaskId.eq(task_id))
            .into_model::<ListedRow>()
            .one(&self.db.orm)
            .await?
            .map(Listed::try_from)
            .transpose()
    }

    /// File a proposal as open and return it.
    pub async fn create(&self, new: NewTaskProposal<'_>) -> Result<TaskProposal> {
        let id = Uuid::now_v7();
        // `state` is left to its default, `open`.
        let row = ActiveModel {
            id: Set(id),
            workspace_id: Set(new.workspace_id),
            project_id: Set(new.project_id),
            issue_id: Set(Some(new.issue_id)),
            run_id: Set(Some(new.run_id)),
            agent_id: Set(Some(new.agent_id)),
            title: Set(new.title.to_string()),
            body: Set(new.body.to_string()),
            reason: Set(new.reason.to_string()),
            created_at: Set(now_rfc3339()),
            ..Default::default()
        };
        TaskProposals::insert(row)
            .exec_without_returning(&self.db.orm)
            .await?;
        self.get(id).await
    }

    /// The proposal a run filed, or `None` before it filed one.
    pub async fn of_run(&self, run_id: Uuid) -> Result<Option<TaskProposal>> {
        TaskProposals::find()
            .filter(Column::RunId.eq(run_id))
            .order_by_asc(Column::CreatedAt)
            .order_by_asc(Column::Id)
            .one(&self.db.orm)
            .await?
            .map(TaskProposal::try_from)
            .transpose()
    }

    /// A project's open proposals, newest first, at most `limit`. `None` is
    /// the proposals that belong to no project.
    pub async fn open_in(
        &self,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
        limit: i64,
    ) -> Result<Vec<Listed>> {
        let rows = listed()
            .filter(Column::WorkspaceId.eq(workspace_id))
            .filter(in_project(project_id))
            .filter(Column::State.eq("open"))
            .order_by_desc(Column::CreatedAt)
            .order_by_desc(Column::Id)
            .limit(row_limit(limit))
            .into_model::<ListedRow>()
            .all(&self.db.orm)
            .await?;
        rows.into_iter().map(Listed::try_from).collect()
    }

    /// How many open proposals `open_in` would list without a limit.
    pub async fn count_open_in(&self, workspace_id: Uuid, project_id: Option<Uuid>) -> Result<i64> {
        let count = TaskProposals::find()
            .filter(Column::WorkspaceId.eq(workspace_id))
            .filter(in_project(project_id))
            .filter(Column::State.eq("open"))
            .count(&self.db.orm)
            .await?;
        Ok(i64::try_from(count)?)
    }

    /// A proposal with this title that is still open or was dismissed, letters
    /// compared without case. An accepted one does not count: its task is
    /// what stands for it now.
    pub async fn standing(&self, workspace_id: Uuid, title: &str) -> Result<Option<TaskProposal>> {
        TaskProposals::find()
            .filter(Column::WorkspaceId.eq(workspace_id))
            .filter(
                Expr::expr(Func::lower(Expr::col(Column::Title))).eq(Func::lower(Expr::val(title))),
            )
            .filter(Column::State.is_in(["open", "dismissed"]))
            .order_by_desc(Column::CreatedAt)
            .one(&self.db.orm)
            .await?
            .map(TaskProposal::try_from)
            .transpose()
    }

    /// Take an open proposal out of the open ones, as `state`, for the person
    /// who decided. `false` when it was no longer open: of two people who
    /// decide at once, one does.
    pub async fn decide(&self, id: Uuid, state: &str, decided_by: Uuid) -> Result<bool> {
        let updated = TaskProposals::update_many()
            .col_expr(Column::State, Expr::val(state))
            .col_expr(Column::DecidedBy, Expr::val(decided_by))
            .col_expr(Column::DecidedAt, Expr::val(now_rfc3339()))
            .filter(Column::Id.eq(id))
            .filter(Column::State.eq("open"))
            .exec(&self.db.orm)
            .await?;
        Ok(updated.rows_affected > 0)
    }

    /// Record the task an accepted proposal became.
    pub async fn set_task(&self, id: Uuid, task_id: Uuid) -> Result<()> {
        TaskProposals::update_many()
            .col_expr(Column::TaskId, Expr::val(task_id))
            .filter(Column::Id.eq(id))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Put a proposal back among the open ones: accepting it failed before a
    /// task was filed.
    pub async fn reopen(&self, id: Uuid) -> Result<()> {
        TaskProposals::update_many()
            .col_expr(Column::State, Expr::val("open"))
            .col_expr(Column::DecidedBy, Expr::val(Option::<Uuid>::None))
            .col_expr(Column::DecidedAt, Expr::val(Option::<String>::None))
            .filter(Column::Id.eq(id))
            .filter(Column::TaskId.is_null())
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;

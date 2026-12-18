//! What a Lumi question's job touched, read from its calls: the panel's
//! reading state and an answer's sources.

use super::{rowid, McpCallService};
use anyhow::Result;
use hulahoop_entity::mcp_calls::{Column, Relation};
use hulahoop_entity::prelude::{Artifacts, McpCalls, RunnerJobs};
use hulahoop_entity::{artifacts, issues, runner_jobs};
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{
    ColumnTrait, EntityTrait, FromQueryResult, JoinType, Order, PaginatorTrait, QueryFilter,
    QueryOrder, QuerySelect, RelationTrait, Select,
};
use uuid::Uuid;

/// A call by a Lumi job that named a task.
#[derive(Debug, Clone, PartialEq, Eq, FromQueryResult)]
pub struct Touch {
    pub tool: String,
    pub issue_id: Uuid,
    pub key: String,
    pub title: String,
}

/// The calls of the Lumi job `job` that named a task, with that task's key
/// and title, read with `.into_model::<Touch>()`.
fn touches(job: Uuid) -> Select<McpCalls> {
    McpCalls::find()
        .select_only()
        .column(Column::Tool)
        .column(Column::IssueId)
        .column_as(issues::Column::IssueKey, "key")
        .column_as(issues::Column::Title, "title")
        .join(JoinType::InnerJoin, Relation::Issues.def())
        .filter(Column::LumiJobId.eq(job))
}

/// True while the call's job is running.
fn job_running() -> Expr {
    Expr::exists(
        Query::select()
            .expr(Expr::val(1))
            .from(RunnerJobs)
            .and_where(
                Expr::col((RunnerJobs, runner_jobs::Column::Id))
                    .equals((McpCalls, Column::LumiJobId)),
            )
            .and_where(Expr::col((RunnerJobs, runner_jobs::Column::Status)).eq("running"))
            .to_owned(),
    )
}

impl McpCallService<'_> {
    /// The calls of the Lumi job `job` that worked and named a task, oldest
    /// first.
    pub async fn touched_by_job(&self, job: Uuid) -> Result<Vec<Touch>> {
        Ok(touches(job)
            .filter(Column::Ok.eq(1))
            .order_by_asc(Column::CreatedAt)
            .order_by(rowid(), Order::Asc)
            .into_model::<Touch>()
            .all(&self.db.orm)
            .await?)
    }

    /// How many calls the Lumi job `job` made, refused ones included.
    pub async fn calls_of_job(&self, job: Uuid) -> Result<i64> {
        let count = McpCalls::find()
            .filter(Column::LumiJobId.eq(job))
            .count(&self.db.orm)
            .await?;
        Ok(i64::try_from(count)?)
    }

    /// How many calls of `tool` by the Lumi job `job` worked.
    pub async fn worked_in_job(&self, job: Uuid, tool: &str) -> Result<i64> {
        let count = McpCalls::find()
            .filter(Column::LumiJobId.eq(job))
            .filter(Column::Tool.eq(tool))
            .filter(Column::Ok.eq(1))
            .count(&self.db.orm)
            .await?;
        Ok(i64::try_from(count)?)
    }

    /// The task of the newest call of the Lumi job `job` that named one, while
    /// the job runs. A later call that names no task leaves this one showing.
    pub async fn reading_of_job(&self, job: Uuid) -> Result<Option<Touch>> {
        Ok(touches(job)
            .filter(job_running())
            .order_by_desc(Column::CreatedAt)
            .order_by(rowid(), Order::Desc)
            .into_model::<Touch>()
            .one(&self.db.orm)
            .await?)
    }
}

/// An artifact a Lumi job read with `read_artifact`.
#[derive(Debug, Clone, PartialEq, Eq, FromQueryResult)]
pub struct ArtifactTouch {
    pub artifact_id: Uuid,
    pub workspace_id: Uuid,
    pub title: String,
    pub milestone_id: Option<Uuid>,
    pub project_id: Option<Uuid>,
    pub issue_id: Option<Uuid>,
}

impl McpCallService<'_> {
    /// The artifacts the Lumi job `job` read, one row a read, oldest first.
    /// An artifact deleted since is left out.
    pub async fn artifacts_read_by_job(&self, job: Uuid) -> Result<Vec<ArtifactTouch>> {
        // No foreign key from artifact_id, so the schema gives no relation.
        let artifact = McpCalls::belongs_to(Artifacts)
            .from(Column::ArtifactId)
            .to(artifacts::Column::Id);
        // Only the artifact's own workspace and task: the call has columns
        // of the same names.
        Ok(McpCalls::find()
            .select_only()
            .column(Column::ArtifactId)
            .column(artifacts::Column::WorkspaceId)
            .column(artifacts::Column::Title)
            .column(artifacts::Column::MilestoneId)
            .column(artifacts::Column::ProjectId)
            .column(artifacts::Column::IssueId)
            .join(JoinType::InnerJoin, artifact.into())
            .filter(Column::LumiJobId.eq(job))
            .filter(Column::Ok.eq(1))
            .filter(Column::Tool.eq("read_artifact"))
            .order_by_asc(Column::CreatedAt)
            .order_by(rowid(), Order::Asc)
            .into_model::<ArtifactTouch>()
            .all(&self.db.orm)
            .await?)
    }
}

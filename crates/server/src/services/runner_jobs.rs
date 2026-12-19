//! Jobs for the runner that are not turns: fetching a repository, preflight,
//! opening a pull request, cleaning a checkout up, asking Lumi.

use crate::db::{now_rfc3339, Db};
use crate::model::RunnerJob;
use anyhow::{anyhow, Result};
use hulahoop_entity::prelude::RunnerJobs;
use hulahoop_entity::runner_jobs::{ActiveModel, Column};
use sea_orm::sea_query::{Expr, ExprTrait, Func};
use sea_orm::ActiveValue::Set;
use sea_orm::{
    ColumnTrait, ConnectionTrait, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder, QuerySelect,
};
use serde_json::Value;
use uuid::Uuid;

/// A Lumi job's kind and status, and the login it was issued.
pub struct IssuedLogin {
    pub kind: String,
    pub status: String,
    pub credential_refresh: Option<String>,
}

/// What a task's pull request was last pushed with.
pub struct Pushed {
    /// The run whose head was pushed.
    pub run_id: Option<String>,
    /// The pin of the text an agent gave; `None` when it gave none.
    pub text: Option<String>,
}

/// Every read and write of a runner job. It holds the database; what it
/// returns is plain data.
pub struct RunnerJobService<'a> {
    db: &'a Db,
}

impl<'a> RunnerJobService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// One job by id, or `None` when there is none.
    pub async fn find(&self, id: Uuid) -> Result<Option<RunnerJob>> {
        let row = RunnerJobs::find_by_id(id).one(&self.db.orm).await?;
        row.map(RunnerJob::try_from).transpose()
    }

    /// One job by id. A missing one is an error.
    pub async fn get(&self, id: Uuid) -> Result<RunnerJob> {
        self.find(id)
            .await?
            .ok_or_else(|| anyhow!("job {id} not found"))
    }

    /// Queue a job and return its id.
    pub async fn queue(
        &self,
        repo_id: Uuid,
        issue_id: Option<Uuid>,
        kind: &str,
        payload: Value,
    ) -> Result<Uuid> {
        self.queue_as(Uuid::now_v7(), repo_id, issue_id, kind, payload)
            .await
    }

    /// Queue a job under an id chosen beforehand, for a caller that prepares
    /// the job's folder before the job exists.
    pub async fn queue_as(
        &self,
        id: Uuid,
        repo_id: Uuid,
        issue_id: Option<Uuid>,
        kind: &str,
        payload: Value,
    ) -> Result<Uuid> {
        let row = ActiveModel {
            id: Set(id),
            repo_id: Set(Some(repo_id)),
            issue_id: Set(issue_id),
            kind: Set(kind.to_string()),
            payload: Set(payload.to_string()),
            status: Set("queued".to_string()),
            created_at: Set(now_rfc3339()),
            ..Default::default()
        };
        RunnerJobs::insert(row)
            .exec_without_returning(&self.db.orm)
            .await?;
        Ok(id)
    }

    /// Record how a running job ended, inside the transaction that acts on
    /// its result. Returns `false` when the job was not running: it was
    /// already finished, and nothing should be done twice.
    pub async fn finish_in<C: ConnectionTrait>(
        connection: &C,
        id: Uuid,
        status: &str,
        result: &Value,
        error: Option<&str>,
    ) -> Result<bool> {
        let updated = RunnerJobs::update_many()
            .col_expr(Column::Status, Expr::val(status))
            .col_expr(Column::Result, Expr::val(result.to_string()))
            .col_expr(Column::Error, Expr::val(error.map(str::to_string)))
            .col_expr(Column::FinishedAt, Expr::val(now_rfc3339()))
            .filter(Column::Id.eq(id))
            .filter(Column::Status.eq("running"))
            .exec(connection)
            .await?;
        Ok(updated.rows_affected > 0)
    }

    /// Fail a job nobody claimed, inside `connection`'s transaction; false
    /// when a runner claimed it first or it was already over.
    pub async fn expire_queued_in<C: ConnectionTrait>(
        connection: &C,
        id: Uuid,
        error: &str,
    ) -> Result<bool> {
        let updated = RunnerJobs::update_many()
            .col_expr(Column::Status, Expr::val("failed"))
            .col_expr(Column::Error, Expr::val(error))
            .col_expr(Column::FinishedAt, Expr::val(now_rfc3339()))
            .filter(Column::Id.eq(id))
            .filter(Column::Status.eq("queued"))
            .exec(connection)
            .await?;
        Ok(updated.rows_affected > 0)
    }

    /// Lumi jobs a runner claimed before `cutoff` and never finished.
    pub async fn stale_lumi(&self, cutoff: &str) -> Result<Vec<Uuid>> {
        Ok(RunnerJobs::find()
            .select_only()
            .column(Column::Id)
            .filter(Column::Kind.eq("lumi"))
            .filter(Column::Status.eq("running"))
            .filter(Column::ClaimedAt.lt(cutoff))
            .into_tuple()
            .all(&self.db.orm)
            .await?)
    }

    /// Whether a preflight of `agent_id` in this repository is already queued
    /// or running, so a second one is not queued beside it.
    pub async fn preflight_pending(&self, repo_id: Uuid, agent_id: Uuid) -> Result<bool> {
        let existing: Option<Uuid> = RunnerJobs::find()
            .select_only()
            .column(Column::Id)
            .filter(Column::RepoId.eq(repo_id))
            .filter(Column::Kind.eq("preflight"))
            .filter(Column::Status.is_in(["queued", "running"]))
            .filter(payload_field("$.agent_id").eq(agent_id.to_string()))
            .into_tuple()
            .one(&self.db.orm)
            .await?;
        Ok(existing.is_some())
    }

    /// Whether a push for the task's pull request is queued or running. One
    /// push runs at a time.
    pub async fn open_pr_pending(&self, issue_id: Uuid) -> Result<bool> {
        let pending = RunnerJobs::find()
            .filter(Column::IssueId.eq(issue_id))
            .filter(Column::Kind.eq("open_pr"))
            .filter(Column::Status.is_in(["queued", "running"]))
            .count(&self.db.orm)
            .await?;
        Ok(pending > 0)
    }

    /// What the task's newest successful push published: the run whose head
    /// it carried and the pin of the text an agent gave (`None`: no text), as
    /// the job's payload holds them.
    pub async fn last_push(&self, issue_id: Uuid) -> Result<Option<Pushed>> {
        let pushed: Option<(Option<String>, Option<String>)> = RunnerJobs::find()
            .select_only()
            .expr(payload_field("$.run_id"))
            .expr(payload_field("$.text"))
            .filter(Column::IssueId.eq(issue_id))
            .filter(Column::Kind.eq("open_pr"))
            .filter(Column::Status.eq("succeeded"))
            .order_by_desc(Column::CreatedAt)
            .into_tuple()
            .one(&self.db.orm)
            .await?;
        Ok(pushed.map(|(run_id, text)| Pushed { run_id, text }))
    }

    /// Why the repository's newest finished fetch failed; `None` when it
    /// succeeded or none has finished.
    pub async fn last_fetch_problem(&self, repo_id: Uuid) -> Result<Option<String>> {
        let newest: Option<(String, Option<String>)> = RunnerJobs::find()
            .select_only()
            .columns([Column::Status, Column::Error])
            .filter(Column::RepoId.eq(repo_id))
            .filter(Column::Kind.eq("fetch"))
            .filter(Column::Status.is_in(["succeeded", "failed"]))
            .order_by_desc(Column::FinishedAt)
            .order_by_desc(Column::Id)
            .into_tuple()
            .one(&self.db.orm)
            .await?;
        Ok(newest
            .filter(|(status, _)| status == "failed")
            .and_then(|(_, error)| error))
    }

    /// How many cleanups were queued for the task after `since`.
    pub async fn cleanups_since(&self, issue_id: Uuid, since: &str) -> Result<i64> {
        let count = RunnerJobs::find()
            .filter(Column::Kind.eq("cleanup"))
            .filter(Column::IssueId.eq(issue_id))
            .filter(Column::CreatedAt.gt(since))
            .count(&self.db.orm)
            .await?;
        Ok(i64::try_from(count)?)
    }

    /// Take back a queued cleanup of this checkout: the task is using it
    /// again.
    pub async fn cancel_cleanup(&self, issue_id: Uuid, checkout: &str) -> Result<()> {
        RunnerJobs::delete_many()
            .filter(Column::Kind.eq("cleanup"))
            .filter(Column::Status.eq("queued"))
            .filter(Column::IssueId.eq(issue_id))
            .filter(payload_field("$.checkout").eq(checkout))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// A job's kind and status with the login it was issued, for a runner
    /// handing a refreshed login back.
    pub async fn issued_login(&self, id: Uuid) -> Result<Option<IssuedLogin>> {
        let row: Option<(String, String, Option<String>)> = RunnerJobs::find_by_id(id)
            .select_only()
            .columns([Column::Kind, Column::Status, Column::CredentialRefresh])
            .into_tuple()
            .one(&self.db.orm)
            .await?;
        Ok(row.map(|(kind, status, credential_refresh)| IssuedLogin {
            kind,
            status,
            credential_refresh,
        }))
    }

    /// Record the login a job was issued, so only that one is accepted back.
    pub async fn set_issued_login(
        &self,
        id: Uuid,
        credential_refresh: Option<String>,
    ) -> Result<()> {
        RunnerJobs::update_many()
            .col_expr(Column::CredentialRefresh, Expr::val(credential_refresh))
            .filter(Column::Id.eq(id))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }
}

/// A field of the job's JSON payload, as SQLite's `json_extract` reads it.
/// The query builder has no name for that function.
fn payload_field(path: &str) -> Expr {
    Func::cust("json_extract")
        .arg(Expr::col(Column::Payload))
        .arg(path)
        .into()
}

mod active;
mod claim;
mod rows;

pub use active::ActiveJob;

#[cfg(test)]
mod tests;

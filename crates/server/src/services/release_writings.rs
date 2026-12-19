//! Release notes written for a repository and one set of ticked tasks, kept
//! beside the drafts. A row is `writing` while its job runs, then `ready`
//! with the text or `failed` with the reason.

use crate::db::{now_rfc3339, Db};
use anyhow::{Context, Result};
use chrono::{DateTime, Duration, Utc};
use hulahoop_entity::prelude::ReleaseWritings;
use hulahoop_entity::release_writings::{ActiveModel, Column};
use sea_orm::sea_query::{Expr, OnConflict};
use sea_orm::ActiveValue::Set;
use sea_orm::{
    ColumnTrait, ConnectionTrait, EntityTrait, PaginatorTrait, QueryFilter, QueryTrait,
    TransactionTrait,
};
use uuid::Uuid;

/// How long a writing may run before it reads as failed.
const STALE_MINUTES: i64 = 15;
const TOOK_TOO_LONG: &str = "the writer took too long";

/// One writing, as stored.
#[derive(Debug, Clone)]
pub struct ReleaseWriting {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub repo_id: Uuid,
    pub input_key: String,
    pub task_count: i64,
    pub status: String,
    pub notes: Option<String>,
    pub reason: Option<String>,
    pub job_id: Option<Uuid>,
    pub asked_by: Option<Uuid>,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

/// Where a writing stands when it is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WritingState {
    Writing,
    Ready(String),
    Failed(String),
}

impl ReleaseWriting {
    /// The state at `now`: a writing left running too long has failed.
    pub fn state(&self, now: DateTime<Utc>) -> WritingState {
        match (self.status.as_str(), &self.notes) {
            ("ready", Some(notes)) => WritingState::Ready(notes.clone()),
            ("writing", _) if now - self.started_at < Duration::minutes(STALE_MINUTES) => {
                WritingState::Writing
            }
            ("writing", _) => WritingState::Failed(TOOK_TOO_LONG.into()),
            _ => WritingState::Failed(self.reason.clone().unwrap_or_default()),
        }
    }
}

/// A writing about to start.
pub struct NewWriting {
    pub workspace_id: Uuid,
    pub repo_id: Uuid,
    pub input_key: String,
    pub task_count: i64,
    pub job_id: Uuid,
    pub asked_by: Uuid,
}

/// Every read and write of `release_writings`.
pub struct ReleaseWritingService<'a> {
    db: &'a Db,
}

impl<'a> ReleaseWritingService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// The writing of `repo` for the tasks behind `key`.
    pub async fn find(&self, repo: Uuid, key: &str) -> Result<Option<ReleaseWriting>> {
        ReleaseWritings::find()
            .filter(Column::RepoId.eq(repo))
            .filter(Column::InputKey.eq(key))
            .one(&self.db.orm)
            .await?
            .map(ReleaseWriting::try_from)
            .transpose()
    }

    /// Start writing: a new row, or the row for the same tasks started over
    /// with a new job, its old text and reason cleared.
    pub async fn begin(&self, new: &NewWriting) -> Result<Uuid> {
        // Built rather than executed by SeaORM: this build has no `RETURNING`
        // support, and reading the id in a second statement would let two
        // tries both insert.
        let start_over = OnConflict::columns([Column::RepoId, Column::InputKey])
            .update_columns([
                Column::Status,
                Column::Notes,
                Column::Reason,
                Column::FinishedAt,
                Column::TaskCount,
                Column::JobId,
                Column::AskedBy,
                Column::StartedAt,
            ])
            .to_owned();
        let upsert = ReleaseWritings::insert(new_row(new))
            .on_conflict(start_over)
            .into_query()
            .returning_col(Column::Id)
            .to_owned();
        let row = self.db.orm.query_one(&upsert).await?;
        Ok(row
            .context("a writing's upsert returned no id")?
            .try_get_by_index::<Uuid>(0)?)
    }

    /// How many writings of `repo` started at or after `since`.
    pub async fn started_since(&self, repo: Uuid, since: DateTime<Utc>) -> Result<i64> {
        let count = ReleaseWritings::find()
            .filter(Column::RepoId.eq(repo))
            .filter(Column::StartedAt.gte(since.to_rfc3339()))
            .count(&self.db.orm)
            .await?;
        Ok(i64::try_from(count)?)
    }

    /// The job `job`'s notes, when it is still the writing's job.
    pub async fn finish_in<C: ConnectionTrait>(
        connection: &C,
        job: Uuid,
        notes: &str,
    ) -> Result<()> {
        Self::end_in(connection, job, "ready", Some(notes), None).await
    }

    /// The job `job` failed, when it is still the writing's job.
    pub async fn fail_in<C: ConnectionTrait>(
        connection: &C,
        job: Uuid,
        reason: &str,
    ) -> Result<()> {
        Self::end_in(connection, job, "failed", None, Some(reason)).await
    }

    /// Fail the writing whose job could not be queued.
    pub async fn fail(&self, job: Uuid, reason: &str) -> Result<()> {
        let tx = self.db.orm.begin().await?;
        Self::fail_in(&tx, job, reason).await?;
        tx.commit().await?;
        Ok(())
    }

    /// A superseded job matches no row, so its late answer changes nothing.
    async fn end_in<C: ConnectionTrait>(
        connection: &C,
        job: Uuid,
        status: &str,
        notes: Option<&str>,
        reason: Option<&str>,
    ) -> Result<()> {
        ReleaseWritings::update_many()
            .col_expr(Column::Status, Expr::val(status))
            .col_expr(Column::Notes, Expr::val(notes.map(str::to_string)))
            .col_expr(Column::Reason, Expr::val(reason.map(str::to_string)))
            .col_expr(Column::FinishedAt, Expr::val(now_rfc3339()))
            .filter(Column::JobId.eq(job))
            .filter(Column::Status.eq("writing"))
            .exec(connection)
            .await?;
        Ok(())
    }
}

/// A writing as it starts; the text, reason and finish are NULL so that a
/// writing started over clears them.
fn new_row(new: &NewWriting) -> ActiveModel {
    ActiveModel {
        id: Set(Uuid::now_v7()),
        workspace_id: Set(new.workspace_id),
        repo_id: Set(new.repo_id),
        input_key: Set(new.input_key.clone()),
        task_count: Set(new.task_count),
        status: Set("writing".to_string()),
        notes: Set(None),
        reason: Set(None),
        job_id: Set(Some(new.job_id)),
        asked_by: Set(Some(new.asked_by)),
        started_at: Set(now_rfc3339()),
        finished_at: Set(None),
    }
}

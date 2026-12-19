//! Release notes written for a repository and one set of ticked tasks, kept
//! beside the drafts. A row is `writing` while its job runs, then `ready`
//! with the text or `failed` with the reason.

use crate::db::{now_rfc3339, Db};
use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use sea_orm::{ConnectionTrait, DbBackend, Statement, TransactionTrait};
use uuid::Uuid;

/// How long a writing may run before it reads as failed.
const STALE_MINUTES: i64 = 15;
const TOOK_TOO_LONG: &str = "the writer took too long";

/// One writing, as stored.
#[derive(Debug, Clone, sqlx::FromRow)]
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
        Ok(
            sqlx::query_as("select * from release_writings where repo_id = ? and input_key = ?")
                .bind(repo)
                .bind(key)
                .fetch_optional(&self.db.pool)
                .await?,
        )
    }

    /// Start writing: a new row, or the row for the same tasks started over
    /// with a new job, its old text and reason cleared.
    pub async fn begin(&self, new: &NewWriting) -> Result<Uuid> {
        let now = now_rfc3339();
        Ok(sqlx::query_scalar(
            "insert into release_writings (id, workspace_id, repo_id, input_key, task_count, status, job_id, asked_by, started_at)
             values (?, ?, ?, ?, ?, 'writing', ?, ?, ?)
             on conflict (repo_id, input_key) do update set
                status = 'writing', notes = null, reason = null, finished_at = null,
                task_count = excluded.task_count, job_id = excluded.job_id,
                asked_by = excluded.asked_by, started_at = excluded.started_at
             returning id",
        )
        .bind(Uuid::now_v7())
        .bind(new.workspace_id)
        .bind(new.repo_id)
        .bind(&new.input_key)
        .bind(new.task_count)
        .bind(new.job_id)
        .bind(new.asked_by)
        .bind(&now)
        .fetch_one(&self.db.pool)
        .await?)
    }

    /// How many writings of `repo` started at or after `since`.
    pub async fn started_since(&self, repo: Uuid, since: DateTime<Utc>) -> Result<i64> {
        Ok(sqlx::query_scalar(
            "select count(*) from release_writings where repo_id = ? and started_at >= ?",
        )
        .bind(repo)
        .bind(since.to_rfc3339())
        .fetch_one(&self.db.pool)
        .await?)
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
    // Raw: the releases service is still on sqlx; typed when it moves.
    async fn end_in<C: ConnectionTrait>(
        connection: &C,
        job: Uuid,
        status: &str,
        notes: Option<&str>,
        reason: Option<&str>,
    ) -> Result<()> {
        let statement = Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "update release_writings set status = ?, notes = ?, reason = ?, finished_at = ?
              where job_id = ? and status = 'writing'",
            [
                status.into(),
                notes.map(str::to_string).into(),
                reason.map(str::to_string).into(),
                now_rfc3339().into(),
                job.into(),
            ],
        );
        connection.execute_raw(statement).await?;
        Ok(())
    }
}

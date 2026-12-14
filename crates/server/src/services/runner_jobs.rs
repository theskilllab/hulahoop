//! Jobs for the runner that are not turns: fetching a repository, preflight,
//! opening a pull request, cleaning a checkout up, asking Lumi.

use crate::db::{now_rfc3339, Db};
use crate::engine::{CLEANUP_AFTER_CANCEL_SECS, CLEANUP_MOVED};
use crate::model::RunnerJob;
use anyhow::{anyhow, Result};
use chrono::{Duration, Utc};
use serde_json::Value;
use sqlx::SqliteConnection;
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
        Ok(
            sqlx::query_as::<_, RunnerJob>("select * from runner_jobs where id = ?")
                .bind(id)
                .fetch_optional(&self.db.pool)
                .await?,
        )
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
        sqlx::query(
            "insert into runner_jobs (id, repo_id, issue_id, kind, payload, status, created_at)
             values (?, ?, ?, ?, ?, 'queued', ?)",
        )
        .bind(id)
        .bind(repo_id)
        .bind(issue_id)
        .bind(kind)
        .bind(payload.to_string())
        .bind(now_rfc3339())
        .execute(&self.db.pool)
        .await?;
        Ok(id)
    }

    /// Hand the oldest job that may start to a runner, or `None` when nothing
    /// may. `lumi` picks Lumi's questions or everything else, so a slow job
    /// never holds a question up.
    ///
    /// Two kinds of job wait. Forgetting a mirror waits for every live run of
    /// the repository, whose checkouts are workspaces of it. A cleanup waits
    /// while a run of its task is live or was just cancelled, so a turn never
    /// loses its checkout halfway, and the cleanup of a finished task waits
    /// for the task to be finished.
    pub async fn claim(&self, lumi: bool) -> Result<Option<RunnerJob>> {
        let candidate: Option<RunnerJob> = sqlx::query_as(
            "select * from runner_jobs where status = 'queued' and (kind = 'lumi') = ?
               and not (kind = 'forget_mirror' and exists (
                 select 1 from runs where runs.repo_id = runner_jobs.repo_id
                   and runs.status in ('queued', 'running')))
               and not (kind = 'cleanup' and (
                 exists (
                   select 1 from runs where runs.issue_id = runner_jobs.issue_id
                     and (runs.status in ('queued', 'running')
                       or (runs.status = 'cancelled' and runs.finished_at > ?)))
                 or (json_extract(payload, '$.reason') is not ?
                   and not exists (
                     select 1 from issues where issues.id = runner_jobs.issue_id
                       and issues.status in ('done', 'cancelled')))))
             order by created_at limit 1",
        )
        .bind(lumi)
        .bind((Utc::now() - Duration::seconds(CLEANUP_AFTER_CANCEL_SECS)).to_rfc3339())
        .bind(CLEANUP_MOVED)
        .fetch_optional(&self.db.pool)
        .await?;
        let Some(job) = candidate else {
            return Ok(None);
        };
        // Another runner may have taken it between the read and this write.
        let updated = sqlx::query(
            "update runner_jobs set status = 'running', claimed_at = ? where id = ? and status = 'queued'",
        )
        .bind(now_rfc3339())
        .bind(job.id)
        .execute(&self.db.pool)
        .await?;
        if updated.rows_affected() == 0 {
            return Ok(None);
        }
        self.find(job.id).await
    }

    /// Record how a running job ended, inside the transaction that acts on
    /// its result. Returns `false` when the job was not running: it was
    /// already finished, and nothing should be done twice.
    pub async fn finish_in(
        connection: &mut SqliteConnection,
        id: Uuid,
        status: &str,
        result: &Value,
        error: Option<&str>,
    ) -> Result<bool> {
        let updated = sqlx::query("update runner_jobs set status = ?, result = ?, error = ?, finished_at = ? where id = ? and status = 'running'")
            .bind(status)
            .bind(result.to_string())
            .bind(error)
            .bind(now_rfc3339())
            .bind(id)
            .execute(connection)
            .await?;
        Ok(updated.rows_affected() > 0)
    }

    /// Fail a job nobody claimed, inside `connection`'s transaction; false
    /// when a runner claimed it first or it was already over.
    pub async fn expire_queued_in(
        connection: &mut SqliteConnection,
        id: Uuid,
        error: &str,
    ) -> Result<bool> {
        let updated = sqlx::query(
            "update runner_jobs set status = 'failed', error = ?, finished_at = ? where id = ? and status = 'queued'",
        )
        .bind(error)
        .bind(now_rfc3339())
        .bind(id)
        .execute(connection)
        .await?;
        Ok(updated.rows_affected() > 0)
    }

    /// Lumi jobs a runner claimed before `cutoff` and never finished.
    pub async fn stale_lumi(&self, cutoff: &str) -> Result<Vec<Uuid>> {
        Ok(sqlx::query_scalar(
            "select id from runner_jobs where kind = 'lumi' and status = 'running' and claimed_at < ?",
        )
        .bind(cutoff)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// Whether a preflight of `agent_id` in this repository is already queued
    /// or running, so a second one is not queued beside it.
    pub async fn preflight_pending(&self, repo_id: Uuid, agent_id: Uuid) -> Result<bool> {
        let existing: Option<(Uuid,)> = sqlx::query_as(
            "select id from runner_jobs where repo_id = ? and kind = 'preflight' and status in ('queued', 'running') and json_extract(payload, '$.agent_id') = ?",
        )
        .bind(repo_id)
        .bind(agent_id.to_string())
        .fetch_optional(&self.db.pool)
        .await?;
        Ok(existing.is_some())
    }

    /// Whether a push for the task's pull request is queued or running. One
    /// push runs at a time.
    pub async fn open_pr_pending(&self, issue_id: Uuid) -> Result<bool> {
        let pending: i64 = sqlx::query_scalar(
            "select count(*) from runner_jobs
              where issue_id = ? and kind = 'open_pr' and status in ('queued', 'running')",
        )
        .bind(issue_id)
        .fetch_one(&self.db.pool)
        .await?;
        Ok(pending > 0)
    }

    /// What the task's newest successful push published: the run whose head
    /// it carried and the pin of the text an agent gave (`None`: no text), as
    /// the job's payload holds them.
    pub async fn last_push(&self, issue_id: Uuid) -> Result<Option<Pushed>> {
        Ok(sqlx::query_as(
            "select json_extract(payload, '$.run_id'), json_extract(payload, '$.text') from runner_jobs
              where issue_id = ? and kind = 'open_pr' and status = 'succeeded'
              order by created_at desc limit 1",
        )
        .bind(issue_id)
        .fetch_optional(&self.db.pool)
        .await?
        .map(|(run_id, text)| Pushed { run_id, text }))
    }

    /// Why the repository's newest finished fetch failed; `None` when it
    /// succeeded or none has finished.
    pub async fn last_fetch_problem(&self, repo_id: Uuid) -> Result<Option<String>> {
        let newest: Option<(String, Option<String>)> = sqlx::query_as(
            "select status, error from runner_jobs
              where repo_id = ? and kind = 'fetch' and status in ('succeeded', 'failed')
              order by finished_at desc, id desc limit 1",
        )
        .bind(repo_id)
        .fetch_optional(&self.db.pool)
        .await?;
        Ok(newest
            .filter(|(status, _)| status == "failed")
            .and_then(|(_, error)| error))
    }

    /// How many cleanups were queued for the task after `since`.
    pub async fn cleanups_since(&self, issue_id: Uuid, since: &str) -> Result<i64> {
        Ok(sqlx::query_scalar(
            "select count(*) from runner_jobs where kind = 'cleanup' and issue_id = ? and created_at > ?",
        )
        .bind(issue_id)
        .bind(since)
        .fetch_one(&self.db.pool)
        .await?)
    }

    /// Take back a queued cleanup of this checkout: the task is using it
    /// again.
    pub async fn cancel_cleanup(&self, issue_id: Uuid, checkout: &str) -> Result<()> {
        sqlx::query(
            "delete from runner_jobs where kind = 'cleanup' and status = 'queued'
               and issue_id = ? and json_extract(payload, '$.checkout') = ?",
        )
        .bind(issue_id)
        .bind(checkout)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// A job's kind and status with the login it was issued, for a runner
    /// handing a refreshed login back.
    pub async fn issued_login(&self, id: Uuid) -> Result<Option<IssuedLogin>> {
        let row: Option<(String, String, Option<String>)> =
            sqlx::query_as("select kind, status, credential_refresh from runner_jobs where id = ?")
                .bind(id)
                .fetch_optional(&self.db.pool)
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
        sqlx::query("update runner_jobs set credential_refresh = ? where id = ?")
            .bind(credential_refresh)
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }
}

mod active;

pub use active::ActiveJob;

#[cfg(test)]
mod tests;

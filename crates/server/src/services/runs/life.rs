//! A run's life as the server records it: queued, kept alive by its runner's
//! heartbeat, and ended one of four ways. These are plain writes; when to
//! make them is the engine's decision.
//!
//! Claiming a queued run for a runner is the scheduler's and is not here yet.

use super::RunService;
use crate::db::now_rfc3339;
use crate::model::Run;
use anyhow::Result;
use chrono::{DateTime, Utc};
use sqlx::SqliteConnection;
use uuid::Uuid;

/// A run to queue.
pub struct NewRun<'a> {
    pub id: Uuid,
    pub issue_id: Uuid,
    pub repo_id: Option<Uuid>,
    pub agent_id: Uuid,
    pub model: &'a str,
    pub adapter: &'a str,
    pub connector: Option<&'a str>,
    /// List prices in dollars per million tokens, when the model has them.
    pub price_in_per_million: Option<f64>,
    pub price_out_per_million: Option<f64>,
    pub attempt: i64,
    pub base_bookmark: &'a str,
    /// `None` for a run with no repository.
    pub base_revision: Option<&'a str>,
    pub prompt_revision: &'a str,
    pub artifact_dir: &'a str,
    pub parent_run_id: Option<Uuid>,
    /// No runner claims the run before this time.
    pub not_before: Option<DateTime<Utc>>,
    /// The least memory the run is admitted with.
    pub memory_floor_bytes: Option<i64>,
    /// Why the run waits, shown from the moment it is queued.
    pub wait_reason: Option<&'a str>,
}

/// What keeps a queued run waiting beyond the queue itself: a time before
/// which it is not claimed, a larger memory need, and the reason shown.
#[derive(Debug, Clone, Default)]
pub struct Hold {
    pub not_before: Option<DateTime<Utc>>,
    pub memory_floor_bytes: Option<i64>,
    pub wait_reason: Option<String>,
}

/// What a runner's completion report settles about a run.
pub struct Finished<'a> {
    pub status: &'a str,
    pub exit_code: Option<i64>,
    pub error: Option<&'a str>,
    pub diff_sha: &'a str,
    /// JSON lists.
    pub flags: &'a str,
    pub changed_paths: &'a str,
    /// Kept as it was when the report names none.
    pub head_revision: Option<&'a str>,
    pub commit_name: Option<&'a str>,
    pub commit_email: Option<&'a str>,
    pub tokens_in: i64,
    pub tokens_out: i64,
    pub summary: Option<&'a str>,
    pub finished_at: &'a str,
    /// Why the run stopped, a `StopKind` name; none for a run that succeeded.
    pub stop_kind: Option<&'a str>,
}

/// The lines a run's published head adds and removes against the task's base.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiffSize {
    pub additions: i64,
    pub deletions: i64,
}

/// What a run used and cost, worked out when it ends.
pub struct RunMetrics<'a> {
    pub tokens_in: i64,
    pub tokens_out: i64,
    pub cache_read_tokens: Option<i64>,
    pub cache_write_tokens: Option<i64>,
    pub model_turns: Option<i64>,
    pub tool_calls: Option<i64>,
    pub actual_model: Option<&'a str>,
    pub api_equivalent_usd: Option<f64>,
    pub actual_cost_usd: Option<f64>,
    pub cost_source: Option<&'a str>,
    pub failure_category: Option<&'a str>,
}

impl RunService<'_> {
    /// Queue a run, inside the transaction that counts it on its task.
    pub async fn create_in(connection: &mut SqliteConnection, new: NewRun<'_>) -> Result<()> {
        sqlx::query(
            "insert into runs (id, issue_id, repo_id, agent_id, model, adapter_snapshot, connector_id,
                chosen_connector, price_in_per_million, price_out_per_million, attempt, base_bookmark,
                base_revision, prompt_revision, artifact_dir, parent_run_id, not_before,
                memory_floor_bytes, wait_reason, status, created_at)
             values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'queued', ?)",
        )
        .bind(new.id)
        .bind(new.issue_id)
        .bind(new.repo_id)
        .bind(new.agent_id)
        .bind(new.model)
        .bind(new.adapter)
        .bind(new.connector)
        .bind(new.connector)
        .bind(new.price_in_per_million)
        .bind(new.price_out_per_million)
        .bind(new.attempt)
        .bind(new.base_bookmark)
        .bind(new.base_revision)
        .bind(new.prompt_revision)
        .bind(new.artifact_dir)
        .bind(new.parent_run_id)
        .bind(new.not_before.map(|at| at.to_rfc3339()))
        .bind(new.memory_floor_bytes)
        .bind(new.wait_reason)
        .bind(now_rfc3339())
        .execute(connection)
        .await?;
        Ok(())
    }

    /// Note that a run's runner is still there, with the agent's process and
    /// group when it names them. Zero for either says the agent has exited and
    /// clears it, so a later cancel cannot signal a number the system has
    /// handed out again.
    pub async fn heartbeat(&self, id: Uuid, pid: Option<i64>, pgid: Option<i64>) -> Result<()> {
        sqlx::query(
            "update runs set last_heartbeat_at = ?,
                pid = case when ? = 0 then null else coalesce(?, pid) end,
                pgid = case when ? = 0 then null else coalesce(?, pgid) end
              where id = ?",
        )
        .bind(now_rfc3339())
        .bind(pid)
        .bind(pid)
        .bind(pgid)
        .bind(pgid)
        .bind(id)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// The running runs whose last heartbeat is older than `threshold`, or
    /// that never sent one.
    pub async fn silent_since(&self, threshold: DateTime<Utc>) -> Result<Vec<Run>> {
        Ok(sqlx::query_as::<_, Run>(
            "select * from runs where status = 'running' and (last_heartbeat_at is null or last_heartbeat_at < ?)",
        )
        .bind(threshold.to_rfc3339())
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// Record the sandbox a run's runner reports it ran under.
    pub async fn set_sandbox(&self, id: Uuid, sandbox: &str) -> Result<()> {
        sqlx::query("update runs set sandbox = ? where id = ?")
            .bind(sandbox)
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Record the sandbox a run was told to use, while it is still running:
    /// a run that has ended keeps what its runner reported.
    pub async fn set_sandbox_while_running(&self, id: Uuid, sandbox: &str) -> Result<()> {
        sqlx::query("update runs set sandbox = ? where id = ? and status = 'running'")
            .bind(sandbox)
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// End a run with what its runner reported.
    pub async fn finish(&self, id: Uuid, finished: Finished<'_>) -> Result<()> {
        sqlx::query(
            "update runs set status = ?, exit_code = ?, error = ?, diff_sha = ?, flags = ?,
                changed_paths = ?, head_revision = coalesce(?, head_revision),
                commit_name = ?, commit_email = ?, tokens_in = ?, tokens_out = ?,
                summary = ?, finished_at = ?, stop_kind = ? where id = ?",
        )
        .bind(finished.status)
        .bind(finished.exit_code)
        .bind(finished.error)
        .bind(finished.diff_sha)
        .bind(finished.flags)
        .bind(finished.changed_paths)
        .bind(finished.head_revision)
        .bind(finished.commit_name)
        .bind(finished.commit_email)
        .bind(finished.tokens_in)
        .bind(finished.tokens_out)
        .bind(finished.summary)
        .bind(finished.finished_at)
        .bind(finished.stop_kind)
        .bind(id)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// End a run that sent no completion report: one a person cancelled, one
    /// whose runner went silent, one the server could not finish. `stop_kind`
    /// names why it stopped (none for a cancel); `tokens` is what its
    /// transcript shows it spent, in and out, when that was read.
    pub async fn end_without_report(
        &self,
        id: Uuid,
        status: &str,
        error: &str,
        stop_kind: Option<&str>,
        tokens: Option<(i64, i64)>,
    ) -> Result<()> {
        match tokens {
            Some((tokens_in, tokens_out)) => {
                sqlx::query(
                    "update runs set status = ?, finished_at = ?, error = ?, stop_kind = ?, tokens_in = ?, tokens_out = ? where id = ?",
                )
                .bind(status)
                .bind(now_rfc3339())
                .bind(error)
                .bind(stop_kind)
                .bind(tokens_in)
                .bind(tokens_out)
                .bind(id)
                .execute(&self.db.pool)
                .await?;
            }
            None => {
                sqlx::query(
                    "update runs set status = ?, error = ?, stop_kind = ?, finished_at = ? where id = ?",
                )
                .bind(status)
                .bind(error)
                .bind(stop_kind)
                .bind(now_rfc3339())
                    .bind(id)
                    .execute(&self.db.pool)
                    .await?;
            }
        }
        Ok(())
    }

    /// Keep the server's text for a report of the run's end it could not
    /// read. Only a run still running keeps one; an ended run's reason stands.
    pub async fn note_refused_report(&self, id: Uuid, refusal: &str) -> Result<()> {
        sqlx::query("update runs set report_refused = ? where id = ? and status = 'running'")
            .bind(refusal)
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Record what a run used and cost.
    pub async fn record_metrics(&self, id: Uuid, metrics: RunMetrics<'_>) -> Result<()> {
        sqlx::query(
            "update runs set tokens_in = ?, tokens_out = ?, cache_read_tokens = ?, cache_write_tokens = ?, model_turns = ?, tool_calls = ?, actual_model = ?, api_equivalent_usd = ?, actual_cost_usd = ?, cost_source = ?, failure_category = ? where id = ?",
        )
        .bind(metrics.tokens_in)
        .bind(metrics.tokens_out)
        .bind(metrics.cache_read_tokens)
        .bind(metrics.cache_write_tokens)
        .bind(metrics.model_turns)
        .bind(metrics.tool_calls)
        .bind(metrics.actual_model)
        .bind(metrics.api_equivalent_usd)
        .bind(metrics.actual_cost_usd)
        .bind(metrics.cost_source)
        .bind(metrics.failure_category)
        .bind(id)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Why a run failed, as last recorded.
    pub async fn failure_category(&self, id: Uuid) -> Result<Option<String>> {
        Ok(
            sqlx::query_scalar("select failure_category from runs where id = ?")
                .bind(id)
                .fetch_optional(&self.db.pool)
                .await?
                .flatten(),
        )
    }

    /// Replace why a run failed.
    pub async fn set_failure_category(&self, id: Uuid, category: &str) -> Result<()> {
        sqlx::query("update runs set failure_category = ? where id = ?")
            .bind(category)
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Record the head a run published: the bookmark that names it and, when
    /// the report gave one, its revision.
    pub async fn set_head(&self, id: Uuid, bookmark: &str, revision: Option<&str>) -> Result<()> {
        sqlx::query(
            "update runs set head_bookmark = ?, head_revision = coalesce(?, head_revision) where id = ?",
        )
        .bind(bookmark)
        .bind(revision)
        .bind(id)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Records the size of the head a run published.
    pub async fn set_diff_size(&self, id: Uuid, size: DiffSize) -> Result<()> {
        sqlx::query("update runs set additions = ?, deletions = ? where id = ?")
            .bind(size.additions)
            .bind(size.deletions)
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// A run's status and the mark of the login it was last issued. The mark
    /// identifies a login without being one.
    pub async fn issued_login(&self, id: Uuid) -> Result<Option<(String, Option<String>)>> {
        Ok(
            sqlx::query_as("select status, credential_refresh from runs where id = ?")
                .bind(id)
                .fetch_optional(&self.db.pool)
                .await?,
        )
    }

    /// Record the mark of the login a run was issued.
    pub async fn set_issued_login(&self, id: Uuid, mark: Option<String>) -> Result<()> {
        sqlx::query("update runs set credential_refresh = ? where id = ?")
            .bind(mark)
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Record how a running run is paid for, once: a run that already has a
    /// billing source keeps it.
    pub async fn set_billing(
        &self,
        id: Uuid,
        billing: &str,
        connector: Option<&str>,
        credential_source: &str,
    ) -> Result<()> {
        sqlx::query(
            "update runs set billing_source = ?, connector_id = ?, credential_source = ?
              where id = ? and status = 'running' and billing_source is null",
        )
        .bind(billing)
        .bind(connector)
        .bind(credential_source)
        .bind(id)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// How many runs on a task since `since` were attempts at the work: not
    /// cancelled by a person, not lost to the runner or the server, and not
    /// started again by Hulahoop itself as the remedy of a failure.
    pub async fn attempts_since(&self, issue_id: Uuid, since: &str) -> Result<i64> {
        Ok(sqlx::query_scalar(
            "select count(*) from runs where issue_id = ? and created_at >= ? and status != 'cancelled' and coalesce(failure_category, '') != 'runner'
               and id not in (select next_run_id from run_remedies where next_run_id is not null)",
        )
        .bind(issue_id)
        .bind(since)
        .fetch_one(&self.db.pool)
        .await?)
    }

    /// The runs `attempts_since` leaves out: `(cancelled by a person, lost to
    /// the runner or the server)`. A cancelled run counts as cancelled only.
    pub async fn not_attempts_since(&self, issue_id: Uuid, since: &str) -> Result<(i64, i64)> {
        Ok(sqlx::query_as(
            "select coalesce(sum(status = 'cancelled'), 0), coalesce(sum(status != 'cancelled' and failure_category = 'runner'), 0) from runs where issue_id = ? and created_at >= ?",
        )
        .bind(issue_id)
        .bind(since)
        .fetch_one(&self.db.pool)
        .await?)
    }

    /// The closing message of the newest successful run by another agent on a
    /// task between two moments. The outer `None` says there was no such run.
    pub async fn summary_by_another(
        &self,
        issue_id: Uuid,
        agent_id: Uuid,
        after: DateTime<Utc>,
        before: DateTime<Utc>,
    ) -> Result<Option<Option<String>>> {
        Ok(sqlx::query_scalar(
            "select summary from runs
              where issue_id = ? and agent_id != ? and status = 'succeeded'
                and created_at > ? and created_at < ?
              order by created_at desc limit 1",
        )
        .bind(issue_id)
        .bind(agent_id)
        .bind(after)
        .bind(before)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// When the latest other run on a task started, as stored.
    pub async fn last_start_before(&self, issue_id: Uuid, run_id: Uuid) -> Result<Option<String>> {
        Ok(sqlx::query_scalar(
            "select started_at from runs
              where issue_id = ? and id <> ? and started_at is not null
              order by julianday(started_at) desc limit 1",
        )
        .bind(issue_id)
        .bind(run_id)
        .fetch_optional(&self.db.pool)
        .await?
        .flatten())
    }
}

//! A run's life as the server records it: queued, kept alive by its runner's
//! heartbeat, and ended one of four ways. These are plain writes; when to
//! make them is the engine's decision.
//!
//! Claiming a queued run for a runner is the scheduler's and is not here yet.

use super::{update, RunService};
use crate::db::now_rfc3339;
use crate::model::Run;
use anyhow::Result;
use chrono::{DateTime, Utc};
use hulahoop_entity::prelude::Runs;
use hulahoop_entity::runs::{ActiveModel, Column};
use sea_orm::sea_query::Expr;
use sea_orm::ActiveValue::Set;
use sea_orm::{ColumnTrait, Condition, ConnectionTrait, EntityTrait, QueryFilter, UpdateMany};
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

impl RunService<'_> {
    /// Queue a run, inside the transaction that counts it on its task.
    pub async fn create_in<C: ConnectionTrait>(connection: &C, new: NewRun<'_>) -> Result<()> {
        let run = ActiveModel {
            id: Set(new.id),
            issue_id: Set(new.issue_id),
            repo_id: Set(new.repo_id),
            agent_id: Set(new.agent_id),
            model: Set(new.model.to_owned()),
            adapter_snapshot: Set(Some(new.adapter.to_owned())),
            connector_id: Set(new.connector.map(str::to_owned)),
            chosen_connector: Set(new.connector.map(str::to_owned)),
            price_in_per_million: Set(new.price_in_per_million),
            price_out_per_million: Set(new.price_out_per_million),
            attempt: Set(new.attempt),
            base_bookmark: Set(new.base_bookmark.to_owned()),
            base_revision: Set(new.base_revision.map(str::to_owned)),
            prompt_revision: Set(new.prompt_revision.to_owned()),
            artifact_dir: Set(new.artifact_dir.to_owned()),
            parent_run_id: Set(new.parent_run_id),
            not_before: Set(new.not_before.map(|at| at.to_rfc3339())),
            memory_floor_bytes: Set(new.memory_floor_bytes),
            wait_reason: Set(new.wait_reason.map(str::to_owned)),
            status: Set("queued".to_owned()),
            created_at: Set(now_rfc3339()),
            ..Default::default()
        };
        Runs::insert(run).exec_without_returning(connection).await?;
        Ok(())
    }

    /// Note that a run's runner is still there, with the agent's process and
    /// group when it names them. Zero for either says the agent has exited and
    /// clears it, so a later cancel cannot signal a number the system has
    /// handed out again.
    pub async fn heartbeat(&self, id: Uuid, pid: Option<i64>, pgid: Option<i64>) -> Result<()> {
        let beat = update(id).col_expr(Column::LastHeartbeatAt, Expr::val(now_rfc3339()));
        let beat = process(beat, Column::Pid, pid);
        process(beat, Column::Pgid, pgid).exec(&self.db.orm).await?;
        Ok(())
    }

    /// The running runs whose last heartbeat is older than `threshold`, or
    /// that never sent one.
    pub async fn silent_since(&self, threshold: DateTime<Utc>) -> Result<Vec<Run>> {
        let silent = Condition::any()
            .add(Column::LastHeartbeatAt.is_null())
            .add(Column::LastHeartbeatAt.lt(threshold.to_rfc3339()));
        let rows = Runs::find()
            .filter(Column::Status.eq("running"))
            .filter(silent)
            .all(&self.db.orm)
            .await?;
        rows.into_iter().map(Run::try_from).collect()
    }

    /// Record the sandbox a run's runner reports it ran under.
    pub async fn set_sandbox(&self, id: Uuid, sandbox: &str) -> Result<()> {
        update(id)
            .col_expr(Column::Sandbox, Expr::val(sandbox))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Record the sandbox a run was told to use, while it is still running:
    /// a run that has ended keeps what its runner reported.
    pub async fn set_sandbox_while_running(&self, id: Uuid, sandbox: &str) -> Result<()> {
        update(id)
            .col_expr(Column::Sandbox, Expr::val(sandbox))
            .filter(Column::Status.eq("running"))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// End a run with what its runner reported.
    pub async fn finish(&self, id: Uuid, finished: Finished<'_>) -> Result<()> {
        let mut end = update(id)
            .col_expr(Column::Status, Expr::val(finished.status))
            .col_expr(Column::ExitCode, Expr::val(finished.exit_code))
            .col_expr(Column::Error, Expr::val(finished.error))
            .col_expr(Column::DiffSha, Expr::val(finished.diff_sha))
            .col_expr(Column::Flags, Expr::val(finished.flags))
            .col_expr(Column::ChangedPaths, Expr::val(finished.changed_paths))
            .col_expr(Column::CommitName, Expr::val(finished.commit_name))
            .col_expr(Column::CommitEmail, Expr::val(finished.commit_email))
            .col_expr(Column::TokensIn, Expr::val(finished.tokens_in))
            .col_expr(Column::TokensOut, Expr::val(finished.tokens_out))
            .col_expr(Column::Summary, Expr::val(finished.summary))
            .col_expr(Column::FinishedAt, Expr::val(finished.finished_at))
            .col_expr(Column::StopKind, Expr::val(finished.stop_kind));
        if let Some(revision) = finished.head_revision {
            end = end.col_expr(Column::HeadRevision, Expr::val(revision));
        }
        end.exec(&self.db.orm).await?;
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
        let mut end = update(id)
            .col_expr(Column::Status, Expr::val(status))
            .col_expr(Column::FinishedAt, Expr::val(now_rfc3339()))
            .col_expr(Column::Error, Expr::val(error))
            .col_expr(Column::StopKind, Expr::val(stop_kind));
        if let Some((tokens_in, tokens_out)) = tokens {
            end = end
                .col_expr(Column::TokensIn, Expr::val(tokens_in))
                .col_expr(Column::TokensOut, Expr::val(tokens_out));
        }
        end.exec(&self.db.orm).await?;
        Ok(())
    }

    /// Keep the server's text for a report of the run's end it could not
    /// read. Only a run still running keeps one; an ended run's reason stands.
    pub async fn note_refused_report(&self, id: Uuid, refusal: &str) -> Result<()> {
        update(id)
            .col_expr(Column::ReportRefused, Expr::val(refusal))
            .filter(Column::Status.eq("running"))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Record the head a run published: the bookmark that names it and, when
    /// the report gave one, its revision.
    pub async fn set_head(&self, id: Uuid, bookmark: &str, revision: Option<&str>) -> Result<()> {
        let mut head = update(id).col_expr(Column::HeadBookmark, Expr::val(bookmark));
        if let Some(revision) = revision {
            head = head.col_expr(Column::HeadRevision, Expr::val(revision));
        }
        head.exec(&self.db.orm).await?;
        Ok(())
    }

    /// Records the size of the head a run published.
    pub async fn set_diff_size(&self, id: Uuid, size: DiffSize) -> Result<()> {
        update(id)
            .col_expr(Column::Additions, Expr::val(size.additions))
            .col_expr(Column::Deletions, Expr::val(size.deletions))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }
}

/// `update` with the process column `column` as a heartbeat names it: zero
/// clears it, a number sets it, and none leaves it as it is.
fn process(update: UpdateMany<Runs>, column: Column, named: Option<i64>) -> UpdateMany<Runs> {
    match named {
        None => update,
        Some(0) => update.col_expr(column, Expr::val(None::<i64>)),
        Some(number) => update.col_expr(column, Expr::val(number)),
    }
}

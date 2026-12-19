//! Stored run and event rows turned into what the runs service hands out,
//! and the pieces of query its reads share.

use super::reports::RunEvent;
use super::TurnResult;
use crate::event_archive::StoredEvent;
use crate::model::Run;
use crate::services::stored::stored_time;
use anyhow::Result;
use chrono::{DateTime, Utc};
use hulahoop_entity::{run_events, run_turn_results, runs};
use sea_orm::sea_query::{Expr, Func};

/// A stored time compared as SQLite's `julianday` reads it, so text written
/// in either time format orders by the moment it names.
pub(super) fn julianday(time: Expr) -> Expr {
    Func::cust("julianday").arg(time).into()
}

/// A stored optional time, read as sqlx read it; `what` names it in the error.
fn stored_option(text: Option<String>, what: &str) -> Result<Option<DateTime<Utc>>> {
    text.map(|text| stored_time(&text, what)).transpose()
}

impl TryFrom<runs::Model> for Run {
    type Error = anyhow::Error;

    /// `credential_refresh`, `resource_scope`, `peak_process_bytes`,
    /// `cores_allowed` and `events_archived_at` stay behind: `Run` has no
    /// field for them, and the reads that need them ask for them alone.
    fn try_from(row: runs::Model) -> Result<Self> {
        Ok(Run {
            claimed_at: stored_option(row.claimed_at, "a run's claimed_at")?,
            last_heartbeat_at: stored_option(row.last_heartbeat_at, "a run's last_heartbeat_at")?,
            started_at: stored_option(row.started_at, "a run's started_at")?,
            finished_at: stored_option(row.finished_at, "a run's finished_at")?,
            room_asked_at: stored_option(row.room_asked_at, "a run's room_asked_at")?,
            room_granted_at: stored_option(row.room_granted_at, "a run's room_granted_at")?,
            created_at: stored_time(&row.created_at, "a run's created_at")?,
            id: row.id,
            issue_id: row.issue_id,
            repo_id: row.repo_id,
            agent_id: row.agent_id,
            attempt: row.attempt,
            summary: row.summary,
            base_bookmark: row.base_bookmark,
            base_revision: row.base_revision,
            head_revision: row.head_revision,
            head_bookmark: row.head_bookmark,
            additions: row.additions,
            deletions: row.deletions,
            candidate_bookmark: row.candidate_bookmark,
            changed_paths: row.changed_paths,
            parent_run_id: row.parent_run_id,
            runner_id: row.runner_id,
            pid: row.pid,
            pgid: row.pgid,
            toolchain_lock: row.toolchain_lock,
            prompt_revision: row.prompt_revision,
            sandbox: row.sandbox,
            env_keys: row.env_keys,
            artifact_dir: row.artifact_dir,
            diff_sha: row.diff_sha,
            commit_name: row.commit_name,
            commit_email: row.commit_email,
            model: row.model,
            adapter_snapshot: row.adapter_snapshot,
            connector_id: row.connector_id,
            chosen_connector: row.chosen_connector,
            billing_source: row.billing_source,
            credential_source: row.credential_source,
            actual_model: row.actual_model,
            cache_read_tokens: row.cache_read_tokens,
            cache_write_tokens: row.cache_write_tokens,
            model_turns: row.model_turns,
            tool_calls: row.tool_calls,
            api_equivalent_usd: row.api_equivalent_usd,
            actual_cost_usd: row.actual_cost_usd,
            cost_source: row.cost_source,
            failure_category: row.failure_category,
            price_in_per_million: row.price_in_per_million,
            price_out_per_million: row.price_out_per_million,
            pr_url: row.pr_url,
            pr_number: row.pr_number,
            pr_branch: row.pr_branch,
            flags: row.flags,
            status: row.status,
            exit_code: row.exit_code,
            error: row.error,
            tokens_in: row.tokens_in,
            tokens_out: row.tokens_out,
            peak_memory_bytes: row.peak_memory_bytes,
            cpu_cores: row.cpu_cores,
            disk_growth_bytes: row.disk_growth_bytes,
            wait_reason: row.wait_reason,
            wait_detail: row.wait_detail,
            report_refused: row.report_refused,
            not_before: row.not_before,
            memory_floor_bytes: row.memory_floor_bytes,
            stop_kind: row.stop_kind,
            allowance_bytes: row.allowance_bytes,
            room_memory_bytes: row.room_memory_bytes,
            reply_to_comment_id: row.reply_to_comment_id,
        })
    }
}

impl TryFrom<run_events::Model> for RunEvent {
    type Error = anyhow::Error;

    fn try_from(row: run_events::Model) -> Result<Self> {
        Ok(RunEvent {
            created_at: stored_time(&row.created_at, "a run event's created_at")?,
            id: row.id,
            run_id: row.run_id,
            seq: row.seq,
            kind: row.kind,
            payload: row.payload,
        })
    }
}

impl From<run_events::Model> for StoredEvent {
    fn from(row: run_events::Model) -> Self {
        StoredEvent {
            id: row.id,
            seq: row.seq,
            kind: row.kind,
            payload: row.payload,
            created_at: row.created_at,
        }
    }
}

impl From<run_turn_results::Model> for TurnResult {
    /// `notes_saved` and `updated_at` stay behind: the turn's end reads the
    /// count on its own, and the time on none.
    fn from(row: run_turn_results::Model) -> Self {
        TurnResult {
            verdict: row.verdict,
            question: row.question,
            commit_title: row.commit_title,
            repo_id: row.repo_id,
            repo_reason: row.repo_reason,
            split: row.split,
            checks: row.checks,
            return_to: row.return_to,
            return_reason: row.return_reason,
        }
    }
}

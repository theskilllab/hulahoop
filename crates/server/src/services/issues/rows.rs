//! A stored task row turned into what the services hand out, and the
//! pieces of query the task reads share.

use crate::model::{Approval, Issue};
use crate::services::stored::stored_time;
use anyhow::Result;
use hulahoop_entity::issues::Model;
use hulahoop_entity::prelude::{Issues, Runs};
use hulahoop_entity::{approvals, issues, runs};
use sea_orm::sea_query::{Expr, ExprTrait, Query, SelectStatement};

/// A run of the task (`issues`) that is queued or running.
pub(super) fn live_run() -> SelectStatement {
    Query::select()
        .expr(Expr::val(1))
        .from(Runs)
        .and_where(Expr::col((Runs, runs::Column::IssueId)).equals((Issues, issues::Column::Id)))
        .and_where(Expr::col((Runs, runs::Column::Status)).is_in(["queued", "running"]))
        .to_owned()
}

impl TryFrom<Model> for Issue {
    type Error = anyhow::Error;

    /// `merge_checked_at` and `let_through_at` stay behind: `Issue` has no
    /// field for them, and the reads that need them ask for them alone.
    fn try_from(row: Model) -> Result<Self> {
        Ok(Issue {
            run_cap_cleared_at: row
                .run_cap_cleared_at
                .map(|text| stored_time(&text, "a task's run_cap_cleared_at"))
                .transpose()?,
            merged_at: row
                .merged_at
                .map(|text| stored_time(&text, "a task's merged_at"))
                .transpose()?,
            created_at: stored_time(&row.created_at, "a task's created_at")?,
            updated_at: stored_time(&row.updated_at, "a task's updated_at")?,
            ready: row.ready != 0,
            id: row.id,
            workspace_id: row.workspace_id,
            project_id: row.project_id,
            repo_id: row.repo_id,
            milestone_id: row.milestone_id,
            number: row.number,
            issue_key: row.issue_key,
            title: row.title,
            body: row.body,
            status: row.status,
            priority: row.priority,
            status_before_blocked: row.status_before_blocked,
            pinned_comment_id: row.pinned_comment_id,
            attempt: row.attempt,
            run_count: row.run_count,
            current_run_id: row.current_run_id,
            turn_queue: row.turn_queue,
            turn_served: row.turn_served,
            turns_used: row.turns_used,
            turn_returns: row.turn_returns,
            merge_revision: row.merge_revision,
            pr_url: row.pr_url,
            pr_number: row.pr_number,
            pr_branch: row.pr_branch,
            branch_name: row.branch_name,
            pr_title: row.pr_title,
            pr_description: row.pr_description,
            abandon_reason: row.abandon_reason,
            due_date: row.due_date,
            assignee_type: row.assignee_type,
            assignee_id: row.assignee_id,
            onboards_repo_id: row.onboards_repo_id,
            lumi_question_id: row.lumi_question_id,
            line_entered_at: row.line_entered_at,
        })
    }
}

impl TryFrom<approvals::Model> for Approval {
    type Error = anyhow::Error;

    fn try_from(row: approvals::Model) -> Result<Self> {
        Ok(Approval {
            voided_at: row
                .voided_at
                .map(|text| stored_time(&text, "an approval's voided_at"))
                .transpose()?,
            created_at: stored_time(&row.created_at, "an approval's created_at")?,
            id: row.id,
            issue_id: row.issue_id,
            run_id: row.run_id,
            head_revision: row.head_revision,
            diff_sha: row.diff_sha,
            landing_bookmark: row.landing_bookmark,
            acknowledged_flags: row.acknowledged_flags,
            approved_by: row.approved_by,
        })
    }
}

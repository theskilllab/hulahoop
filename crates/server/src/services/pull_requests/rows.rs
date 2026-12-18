//! Stored pull request rows and waiting comments turned into what the
//! service hands out.

use super::{CachedPull, PendingComment};
use crate::services::stored::stored_time;
use anyhow::Result;
use chrono::{DateTime, Utc};
use hulahoop_entity::pull_request_comments::Model as CommentModel;
use sea_orm::FromQueryResult;
use uuid::Uuid;

/// A cached pull request as `cached()` reads it: the row, without the two
/// times the screens never show, and the task that opened it.
#[derive(FromQueryResult)]
pub(super) struct PullRow {
    repo_id: Uuid,
    number: i64,
    repo_name: String,
    title: String,
    url: String,
    state: String,
    draft: i64,
    merged: i64,
    author_login: String,
    author_avatar_url: Option<String>,
    head_ref: String,
    head_sha: String,
    base_ref: String,
    additions: i64,
    deletions: i64,
    changed_files: i64,
    review_state: String,
    changes_requested: i64,
    requested_reviewers: String,
    ci_state: String,
    ci_checked_at: Option<String>,
    mergeable: Option<String>,
    mergeable_checked_at: Option<String>,
    conflict_check_since: Option<String>,
    conflict_check_asks: i64,
    behind_by: Option<i64>,
    created_at: String,
    updated_at: String,
    merged_at: Option<String>,
    issue_id: Option<Uuid>,
}

fn optional_time(text: Option<String>, what: &str) -> Result<Option<DateTime<Utc>>> {
    text.map(|text| stored_time(&text, what)).transpose()
}

impl TryFrom<PullRow> for CachedPull {
    type Error = anyhow::Error;

    fn try_from(row: PullRow) -> Result<Self> {
        Ok(CachedPull {
            ci_checked_at: optional_time(row.ci_checked_at, "a pull request's ci_checked_at")?,
            mergeable_checked_at: optional_time(
                row.mergeable_checked_at,
                "a pull request's mergeable_checked_at",
            )?,
            conflict_check_since: optional_time(
                row.conflict_check_since,
                "a pull request's conflict_check_since",
            )?,
            created_at: stored_time(&row.created_at, "a pull request's created_at")?,
            updated_at: stored_time(&row.updated_at, "a pull request's updated_at")?,
            merged_at: optional_time(row.merged_at, "a pull request's merged_at")?,
            draft: row.draft != 0,
            merged: row.merged != 0,
            repo_id: row.repo_id,
            number: row.number,
            repo_name: row.repo_name,
            title: row.title,
            url: row.url,
            state: row.state,
            author_login: row.author_login,
            author_avatar_url: row.author_avatar_url,
            head_ref: row.head_ref,
            head_sha: row.head_sha,
            base_ref: row.base_ref,
            additions: row.additions,
            deletions: row.deletions,
            changed_files: row.changed_files,
            review_state: row.review_state,
            changes_requested: row.changes_requested,
            requested_reviewers: row.requested_reviewers,
            ci_state: row.ci_state,
            mergeable: row.mergeable,
            conflict_check_asks: row.conflict_check_asks,
            behind_by: row.behind_by,
            issue_id: row.issue_id,
        })
    }
}

impl TryFrom<CommentModel> for PendingComment {
    type Error = anyhow::Error;

    fn try_from(row: CommentModel) -> Result<Self> {
        Ok(PendingComment {
            created_at: stored_time(&row.created_at, "a pull request comment's created_at")?,
            id: row.id,
            path: row.path,
            line: row.line,
            side: row.side,
            body: row.body,
        })
    }
}

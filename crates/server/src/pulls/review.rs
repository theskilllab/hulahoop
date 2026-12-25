//! Reviewing a pull request: the line comments kept here until a review sends them, and the review itself.

use anyhow::{anyhow, bail, Result};
use async_graphql::ID;
use chrono::Utc;
use hulahoop_core::IssueStatus;
use serde_json::Value;
use uuid::Uuid;

use super::detail::review_sent_detail;
use super::{DiffSide, PullRequestComment, PullRequestDetail, ReviewEvent, NO_TOKEN_REASON};
use crate::engine::Engine;
use crate::services::pull_requests::PendingComment;
use crate::services::{IssueService, PullRequestService};

impl Engine {
    pub(super) async fn pending_comments(
        &self,
        repo_id: Uuid,
        number: i64,
        login: Option<&str>,
    ) -> Result<Vec<PullRequestComment>> {
        let rows = PullRequestService::new(&self.db)
            .pending_comments(repo_id, number)
            .await?;
        Ok(rows
            .into_iter()
            .map(|row| comment_out(row, login))
            .collect())
    }

    /// Keeps a line comment in Hulahoop until a review sends it.
    #[allow(clippy::too_many_arguments)]
    pub async fn add_pull_request_comment(
        &self,
        repo_id: Uuid,
        number: i64,
        path: &str,
        line: i64,
        side: DiffSide,
        body: &str,
    ) -> Result<PullRequestComment> {
        if body.trim().is_empty() {
            bail!("a comment needs some text");
        }
        if path.trim().is_empty() || line < 1 {
            bail!("a comment belongs on a line of a file");
        }
        if self.linked_repo(repo_id).await?.is_none() {
            bail!("no linked GitHub repository has id {repo_id}");
        }
        let login = self.token_row().await?.map(|row| row.login);
        let row = PendingComment {
            id: Uuid::now_v7(),
            path: path.to_string(),
            line,
            side: side.as_github().to_string(),
            body: body.trim().to_string(),
            created_at: Utc::now(),
        };
        PullRequestService::new(&self.db)
            .add_comment(repo_id, number, &row, login.as_deref().unwrap_or("you"))
            .await?;
        Ok(comment_out(row, login.as_deref()))
    }

    /// Drops a comment still pending in Hulahoop. One already on GitHub is
    /// GitHub's to delete.
    pub async fn delete_pull_request_comment(&self, id: &str) -> Result<bool> {
        let Ok(id) = Uuid::parse_str(id) else {
            bail!("only a comment still pending in Hulahoop can be deleted here");
        };
        PullRequestService::new(&self.db).delete_comment(id).await
    }

    /// Submits a review on GitHub with every pending line comment. Only once
    /// GitHub accepted it are the comments dropped here and, for a request for
    /// changes, the linked task sent back to In progress with what was asked.
    pub async fn review_pull_request(
        &self,
        repo_id: Uuid,
        number: i64,
        event: ReviewEvent,
        body: Option<&str>,
    ) -> Result<PullRequestDetail> {
        let repo = self
            .linked_repo(repo_id)
            .await?
            .ok_or_else(|| anyhow!("no linked GitHub repository has id {repo_id}"))?;
        let Some((github, login)) = self.personal_github().await? else {
            bail!("{NO_TOKEN_REASON}");
        };
        let pending = PullRequestService::new(&self.db)
            .pending_comments(repo_id, number)
            .await?;
        let note = body.map(str::trim).filter(|note| !note.is_empty());
        // An approval may stand alone, as on GitHub; a change request has to
        // say what should change.
        if event == ReviewEvent::RequestChanges && note.is_none() && pending.is_empty() {
            bail!("a change request needs a note or at least one line comment");
        }
        let comments: Vec<Value> = pending
            .iter()
            .map(|comment| {
                serde_json::json!({
                    "path": comment.path,
                    "line": comment.line,
                    "side": comment.side,
                    "body": comment.body,
                })
            })
            .collect();

        // The same gate the buttons show, on what GitHub says now.
        let fresh = self
            .fresh_pull(&github, &repo, number, Some(&login))
            .await?;
        let blocked = match event {
            ReviewEvent::Approve => &fresh.gate.approve_blocked_reason,
            ReviewEvent::RequestChanges => &fresh.gate.review_blocked_reason,
        };
        if let Some(reason) = blocked {
            bail!("{reason}");
        }

        github
            .create_review(
                &repo.owner,
                &repo.name,
                number,
                event.as_github(),
                note,
                &comments,
            )
            .await?;

        // GitHub has the review. Nothing below may turn that into a failure
        // the person would retry, sending the same review twice: what goes
        // wrong here is logged and the review stands.
        if let Err(error) = self.drop_sent_comments(&pending).await {
            tracing::warn!(
                number,
                "the review was sent, but its comments stay pending here: {error:#}"
            );
        }

        if event == ReviewEvent::RequestChanges {
            if let Some(issue) = IssueService::new(&self.db)
                .find_by_pull_request(repo_id, number)
                .await?
            {
                if issue.status_enum() == IssueStatus::InReview {
                    let mut text = format!("Changes requested on pull request #{number}.");
                    if let Some(note) = note {
                        text.push_str("\n\n");
                        text.push_str(note);
                    }
                    if !pending.is_empty() {
                        text.push_str("\n\nLine comments:");
                        for comment in &pending {
                            text.push_str(&format!(
                                "\n- `{}` line {}: {}",
                                comment.path, comment.line, comment.body
                            ));
                        }
                    }
                    if let Err(error) = self.request_changes(issue.id, &text).await {
                        tracing::warn!(
                            number,
                            "the review was sent, but the task was not sent back: {error:#}"
                        );
                    }
                }
            }
        }

        match self.pull_request_detail(repo_id, number).await {
            Ok(Some(detail)) => Ok(detail),
            outcome => {
                if let Err(error) = &outcome {
                    tracing::warn!(
                        number,
                        "the review was sent, but reading it back failed: {error:#}"
                    );
                }
                Ok(review_sent_detail(fresh))
            }
        }
    }

    /// Drops the comments a review just carried to GitHub, all or none.
    async fn drop_sent_comments(&self, sent: &[PendingComment]) -> Result<()> {
        let ids: Vec<Uuid> = sent.iter().map(|comment| comment.id).collect();
        PullRequestService::new(&self.db)
            .delete_comments(&ids)
            .await
    }
}

fn comment_out(row: PendingComment, login: Option<&str>) -> PullRequestComment {
    PullRequestComment {
        id: ID(row.id.to_string()),
        path: row.path,
        line: row.line,
        side: DiffSide::parse(&row.side),
        body: row.body,
        author_login: login.unwrap_or("you").to_string(),
        created_at: row.created_at,
        pending: true,
        only_in_hulahoop: login.is_none(),
    }
}

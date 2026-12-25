//! One pull request read live from GitHub, with its gate.

use anyhow::{anyhow, Result};
use async_graphql::ID;
use chrono::Utc;
use hulahoop_core::IssueStatus;
use serde_json::Value;
use uuid::Uuid;

use super::reading::{is_merged, non_empty, parse_time};
use super::upkeep::AskedNow;
use super::{
    ci_state, gate, review, CheckRun, DiffSide, Gate, LinkedRepo, MergeMethod, MergeableState,
    PullRequest, PullRequestComment, PullRequestDetail, PullRequestFile, PullRequestReview,
};
use crate::engine::Engine;
use crate::github::Github;
use crate::services::{IssueService, PullRequestService, RunService};

impl Engine {
    /// One pull request, read live from GitHub: its files, comments, reviews
    /// and checks, which merge methods the repository accepts, and which of
    /// the person's buttons are on. Also refreshes the cached row, so the list
    /// agrees with what the person just saw.
    #[expect(
        clippy::too_many_lines,
        reason = "longer than the limit when it was set; split it"
    )]
    pub async fn pull_request_detail(
        &self,
        repo_id: Uuid,
        number: i64,
    ) -> Result<Option<PullRequestDetail>> {
        let Some(repo) = self.linked_repo(repo_id).await? else {
            return Ok(None);
        };
        let login = self.token_row().await?.map(|row| row.login);
        let (fresh, files, comments) = self
            .read_github(&repo, |github| {
                let (owner, name, login) = (repo.owner.clone(), repo.name.clone(), login.clone());
                let repo = repo.clone();
                async move {
                    futures::try_join!(
                        self.fresh_pull(&github, &repo, number, login.as_deref()),
                        github.pull_files(&owner, &name, number),
                        github.review_comments(&owner, &name, number),
                    )
                }
            })
            .await?;
        let Fresh {
            pull,
            reviews,
            runs,
            combined,
            merge_methods,
            pull_request,
            gate,
        } = fresh;
        let last_merge_method = PullRequestService::new(&self.db)
            .last_merge_method(repo_id)
            .await?;

        let mut all_comments: Vec<PullRequestComment> = comments
            .iter()
            // A comment whose line is gone from the current diff (`line` is
            // null: it is outdated) would land on whatever line now carries its
            // old number, so it is left to GitHub's own conversation view.
            .filter(|comment| comment["line"].as_i64().is_some())
            .map(|comment| PullRequestComment {
                id: ID(format!(
                    "github-{}",
                    comment["id"].as_i64().unwrap_or_default()
                )),
                path: comment["path"].as_str().unwrap_or_default().to_string(),
                line: comment["line"].as_i64().unwrap_or(0),
                side: DiffSide::parse(comment["side"].as_str().unwrap_or("RIGHT")),
                body: comment["body"].as_str().unwrap_or_default().to_string(),
                author_login: comment["user"]["login"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                created_at: parse_time(&comment["created_at"]).unwrap_or_else(Utc::now),
                pending: false,
                only_in_hulahoop: false,
            })
            .collect();
        all_comments.extend(
            self.pending_comments(repo_id, number, login.as_deref())
                .await?,
        );

        let mut checks: Vec<CheckRun> = runs
            .iter()
            .map(|run| CheckRun {
                name: run["name"].as_str().unwrap_or_default().to_string(),
                status: run["status"].as_str().unwrap_or_default().to_string(),
                conclusion: non_empty(&run["conclusion"]),
                url: non_empty(&run["html_url"]),
            })
            .collect();
        // Commit statuses read as checks too: one that is pending is still
        // running, any other has settled with its state as the conclusion.
        for status in combined["statuses"].as_array().into_iter().flatten() {
            let state = status["state"].as_str().unwrap_or_default();
            checks.push(CheckRun {
                name: status["context"].as_str().unwrap_or_default().to_string(),
                status: if state == "pending" {
                    "in_progress".to_string()
                } else {
                    "completed".to_string()
                },
                conclusion: (state != "pending").then(|| state.to_string()),
                url: non_empty(&status["target_url"]),
            });
        }

        let can_delete_branch = self.branch_left(&repo, &pull).await;

        Ok(Some(PullRequestDetail {
            pull_request,
            body: non_empty(&pull["body"]),
            files: files
                .iter()
                .map(|file| PullRequestFile {
                    path: file["filename"].as_str().unwrap_or_default().to_string(),
                    previous_path: non_empty(&file["previous_filename"]),
                    status: file["status"].as_str().unwrap_or_default().to_string(),
                    additions: file["additions"].as_i64().unwrap_or_default(),
                    deletions: file["deletions"].as_i64().unwrap_or_default(),
                    patch: file["patch"].as_str().map(str::to_string),
                })
                .collect(),
            comments: all_comments,
            reviews: reviews
                .iter()
                .filter(|review| review["state"].as_str() != Some("PENDING"))
                .map(review_out)
                .collect(),
            checks,
            merge_methods,
            last_merge_method: last_merge_method.as_deref().and_then(MergeMethod::parse),
            can_review: gate.can_review,
            review_blocked_reason: gate.review_blocked_reason,
            can_approve: gate.can_approve,
            approve_blocked_reason: gate.approve_blocked_reason,
            can_merge: gate.can_merge,
            merge_blocked_reason: gate.merge_blocked_reason,
            can_delete_branch,
        }))
    }

    /// The pull request as GitHub has it right now, with what the gate needs:
    /// reviews, CI, the merge methods the repository allows and the linked
    /// task. Refreshes the cached row on the way, so the list agrees.
    pub(super) async fn fresh_pull(
        &self,
        github: &Github,
        repo: &LinkedRepo,
        number: i64,
        login: Option<&str>,
    ) -> Result<Fresh> {
        let (o, r) = (repo.owner.as_str(), repo.name.as_str());
        let pull = github.pull(o, r, number).await?;
        let head = pull["head"]["sha"].as_str().unwrap_or_default().to_string();
        let open = pull["state"].as_str() == Some("open") && !is_merged(&pull);
        let wait = if open {
            Some(self.rerun_wait(github, repo, number, &head).await?)
        } else {
            None
        };
        let (reviews, runs, combined, settings) = futures::try_join!(
            github.reviews(o, r, number),
            github.check_runs(o, r, &head),
            github.combined_status(o, r, &head),
            github.repo(o, r),
        )?;
        let review = review(&pull, &reviews);
        let ci = match wait {
            Some(wait) => {
                self.settle_rerun_wait(wait, ci_state(&runs, &combined))
                    .await?
            }
            None => ci_state(&runs, &combined),
        };
        let before = PullRequestService::new(&self.db)
            .find(repo.id, number)
            .await?;
        // The conflict check is stored too, so the list shows what the person
        // just saw; the gate reads it back from the row.
        let behind_by = if open {
            self.read_behind_by(github, repo, &pull).await?
        } else {
            None
        };
        let asked = AskedNow {
            ci: Some(ci),
            mergeable: Some(MergeableState::from_github(&pull["mergeable"])),
            behind_by,
        };
        self.store_pull(repo, &pull, review, asked, before.as_ref())
            .await?;
        let pull_request = self
            .load_pull(repo.id, number)
            .await?
            .ok_or_else(|| anyhow!("pull request #{number} vanished from the cache"))?;

        let mut merge_methods = Vec::new();
        for (key, method) in [
            ("allow_merge_commit", MergeMethod::Merge),
            ("allow_squash_merge", MergeMethod::Squash),
            ("allow_rebase_merge", MergeMethod::Rebase),
        ] {
            // A token that cannot administer the repository may not be told;
            // GitHub's default then is that every method is allowed.
            if settings[key].as_bool().unwrap_or(true) {
                merge_methods.push(method);
            }
        }
        let task = self.task_merge_block(repo.id, number).await?;
        let gate = gate(login, &pull_request, &merge_methods, task.as_deref());
        Ok(Fresh {
            pull,
            reviews,
            runs,
            combined,
            merge_methods,
            pull_request,
            gate,
        })
    }

    /// Why the task linked to a pull request is not ready for it to merge:
    /// an agent still working on it, or a task that never reached review.
    /// A task already done is fine, as is a pull request with no task.
    async fn task_merge_block(&self, repo_id: Uuid, number: i64) -> Result<Option<String>> {
        let Some(issue) = IssueService::new(&self.db)
            .find_by_pull_request(repo_id, number)
            .await?
        else {
            return Ok(None);
        };
        if RunService::new(&self.db).live_on(issue.id).await?.is_some() {
            return Ok(Some(format!(
                "An agent is still working on {}",
                issue.issue_key
            )));
        }
        Ok(match issue.status_enum() {
            IssueStatus::InReview | IssueStatus::Done => None,
            _ => Some(format!(
                "Move {} to In review before merging",
                issue.issue_key
            )),
        })
    }
}

/// One pull request read fresh from GitHub, with its gate. See
/// [`Engine::fresh_pull`].
pub(super) struct Fresh {
    pull: Value,
    reviews: Vec<Value>,
    runs: Vec<Value>,
    combined: Value,
    pub(super) merge_methods: Vec<MergeMethod>,
    pub(super) pull_request: PullRequest,
    pub(super) gate: Gate,
}

/// The detail a sent review answers with when GitHub cannot be read back:
/// what was fetched just before, with the review's comments no longer pending.
pub(super) fn review_sent_detail(fresh: Fresh) -> PullRequestDetail {
    let Fresh {
        pull,
        reviews,
        merge_methods,
        pull_request,
        gate,
        ..
    } = fresh;
    PullRequestDetail {
        pull_request,
        body: non_empty(&pull["body"]),
        files: Vec::new(),
        comments: Vec::new(),
        reviews: reviews
            .iter()
            .filter(|review| review["state"].as_str() != Some("PENDING"))
            .map(review_out)
            .collect(),
        checks: Vec::new(),
        merge_methods,
        last_merge_method: None,
        can_review: gate.can_review,
        review_blocked_reason: gate.review_blocked_reason,
        can_approve: gate.can_approve,
        approve_blocked_reason: gate.approve_blocked_reason,
        can_merge: gate.can_merge,
        merge_blocked_reason: gate.merge_blocked_reason,
        // A review is only sent on an open pull request.
        can_delete_branch: false,
    }
}

fn review_out(review: &Value) -> PullRequestReview {
    PullRequestReview {
        author_login: review["user"]["login"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        state: review["state"].as_str().unwrap_or_default().to_string(),
        body: non_empty(&review["body"]),
        submitted_at: parse_time(&review["submitted_at"]),
    }
}

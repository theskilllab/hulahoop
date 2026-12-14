//! How a task becomes Done when a person asks for it: every route (a move to
//! Done, the Merge button, the person tool, Lumi) checks the pull request and
//! records the merge in the same write as the status.
//!
//! The server's own moves to Done (onboarding, a parent whose last sub-task
//! finished, an agent's handover) do not come through here: they must not
//! wait on GitHub or be refused by it.

use crate::db;
use crate::engine::Engine;
use crate::github::MergeState;
use crate::model::Issue;
use crate::parents::not_by_hand;
use crate::services::{
    IssueService, PullRequestService, RepoService, RunService, RunnerJobService,
};
use anyhow::{anyhow, bail, Result};
use hulahoop_core::{AuthorType, IssueStatus};
use uuid::Uuid;

mod repair;
#[cfg(test)]
mod tests;
mod unpublished;

/// The merge a finish records in the same write as the status.
pub(crate) struct Merged {
    /// The revision the work became; `None` keeps the one already recorded.
    pub(crate) revision: Option<String>,
    /// When the work merged, which is what the cost screen dates it by.
    pub(crate) at: String,
}

impl Merged {
    fn now(revision: Option<String>) -> Self {
        Self {
            revision,
            at: db::now_rfc3339(),
        }
    }
}

impl Engine {
    /// A person's move to Done: the board, the status menu, the Inbox pane,
    /// the person tool and Lumi. Held to the workflow document, except that a
    /// task whose pull request GitHub says is merged may always finish.
    pub(crate) async fn move_to_done_as(
        &self,
        issue: &Issue,
        actor: Option<Uuid>,
    ) -> Result<Issue> {
        self.finish_by_rule(issue, actor, false).await
    }

    /// Records a merge as GitHub describes it, for the Merge button.
    pub async fn merge_issue(&self, issue_id: Uuid) -> Result<Issue> {
        self.merge_issue_as(issue_id, None).await
    }

    /// [`Self::merge_issue`] on behalf of a person, who is recorded on the
    /// move. Merge has always closed a task In review, whatever the document
    /// says, so it does here too.
    pub async fn merge_issue_as(&self, issue_id: Uuid, actor: Option<Uuid>) -> Result<Issue> {
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        self.finish_by_rule(&issue, actor, true).await
    }

    /// What a person may pick for this task: what the document declares, and
    /// Done when the cached pull request merged. The cache only decides what
    /// is offered; the move itself asks GitHub.
    pub async fn moves_for(&self, issue: &Issue) -> Result<Vec<IssueStatus>> {
        let mut moves = self
            .workflow_moves(issue.workspace_id, issue.status_enum())
            .await?;
        if moves.contains(&IssueStatus::Done) || issue.status_enum().is_terminal() {
            return Ok(moves);
        }
        let (Some(repo_id), Some(number)) = (issue.repo_id, issue.pr_number) else {
            return Ok(moves);
        };
        let cached = PullRequestService::new(&self.db)
            .find(repo_id, number)
            .await?;
        if cached.is_some_and(|pull| pull.merged) {
            moves.push(IssueStatus::Done);
        }
        Ok(moves)
    }

    /// Finishes a task by what it finds, in this order: a finished task is
    /// left as it is; a parent that has not finished is refused, since its
    /// sub-tasks decide its status; an onboarding task closes; a task with no
    /// repository closes; a task with no pull request lands its reviewed
    /// head, or closes when no run published one; a task with a pull request
    /// finishes only when GitHub says it merged. Every check comes before the one write.
    pub async fn finish_task(&self, issue_id: Uuid, actor: Option<Uuid>) -> Result<Issue> {
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        if issue.status_enum().is_terminal() {
            return Ok(issue);
        }
        if self.is_parent(issue.id).await? {
            // A parent finishes when its last sub-task does, never by a
            // person's Merge: closing it here would release what waits on it.
            bail!(not_by_hand(&issue, IssueStatus::Done));
        }
        if issue.onboards_repo_id.is_some() {
            return self
                .move_to_as(issue.id, IssueStatus::Done, actor, Some(&Merged::now(None)))
                .await;
        }
        let Some(repo_id) = issue.repo_id else {
            return self.close_without_repository(&issue, actor).await;
        };
        let Some(number) = issue.pr_number else {
            return self.merge_without_pull_request(&issue, actor).await;
        };
        let state = self.read_merge(&issue, repo_id, number).await?;
        self.finish_pull(&issue, repo_id, number, state, actor)
            .await
    }

    async fn finish_by_rule(
        &self,
        issue: &Issue,
        actor: Option<Uuid>,
        review_closes: bool,
    ) -> Result<Issue> {
        if issue.status_enum() == IssueStatus::Done {
            return Ok(issue.clone());
        }
        if self.moves_as_parent(issue).await? {
            bail!(not_by_hand(issue, IssueStatus::Done));
        }
        let moves = self
            .workflow_moves(issue.workspace_id, issue.status_enum())
            .await?;
        let in_review = issue.status_enum() == IssueStatus::InReview;
        if moves.contains(&IssueStatus::Done) || (review_closes && in_review) {
            return self.finish_task(issue.id, actor).await;
        }
        self.finish_undeclared(issue, &moves, actor).await
    }

    /// A move to Done the document does not declare: allowed only when the
    /// pull request merged and no run is at work on the task, which a person
    /// meets after merging by hand on GitHub while the task sat elsewhere.
    async fn finish_undeclared(
        &self,
        issue: &Issue,
        moves: &[IssueStatus],
        actor: Option<Uuid>,
    ) -> Result<Issue> {
        let (Some(repo_id), Some(number)) = (issue.repo_id, issue.pr_number) else {
            bail!(Self::undeclared(issue, IssueStatus::Done, moves));
        };
        if issue.status_enum().is_terminal() {
            bail!(Self::undeclared(issue, IssueStatus::Done, moves));
        }
        if RunService::new(&self.db).live_on(issue.id).await?.is_some() {
            bail!(
                "{} has a run in progress. Cancel it or let it finish, then move the task.",
                issue.issue_key
            );
        }
        let state = self.read_merge(issue, repo_id, number).await?;
        if !state.merged {
            bail!(
                "The document does not move `{}` to Done, and pull request #{number} {}.",
                issue.status_enum().title(),
                unmerged(&state)
            );
        }
        self.finish_pull(issue, repo_id, number, state, actor).await
    }

    async fn read_merge(&self, issue: &Issue, repo_id: Uuid, number: i64) -> Result<MergeState> {
        self.pull_merge_state(repo_id, number)
            .await
            .map_err(|error| {
                anyhow!(
                    "GitHub could not be asked about pull request #{number}, so {} was not moved: {error:#}",
                    issue.issue_key
                )
            })
    }

    async fn finish_pull(
        &self,
        issue: &Issue,
        repo_id: Uuid,
        number: i64,
        state: MergeState,
        actor: Option<Uuid>,
    ) -> Result<Issue> {
        if !state.merged {
            bail!(not_merged_refusal(issue, number, &state));
        }
        let revision = state
            .merge_commit_sha
            .ok_or_else(|| anyhow!("github reports #{number} merged but names no revision"))?;
        self.record_merge(issue.id, repo_id, &revision, state.merged_at, actor)
            .await
    }

    /// Closes a task that has no repository. There is no code to merge and no
    /// base to move; `merged_at` still dates the finish so cost reporting
    /// attributes the task's effort.
    async fn close_without_repository(&self, issue: &Issue, actor: Option<Uuid>) -> Result<Issue> {
        let closed = self
            .move_to_as(issue.id, IssueStatus::Done, actor, Some(&Merged::now(None)))
            .await?;
        self.comment(
            issue.id,
            AuthorType::Server,
            None,
            "Closed. This task has no repository, so there is nothing to merge.",
            false,
        )
        .await?;
        Ok(closed)
    }

    /// Closes a task whose project has no pull request to read a merge from.
    ///
    /// A repository with no GitHub remote still has a loop in it: the head the
    /// review looked at is what the work became, so it becomes the base and the
    /// merge is recorded against the run's own revision. With no head there
    /// is nothing to land, so the task closes instead.
    async fn merge_without_pull_request(
        &self,
        issue: &Issue,
        actor: Option<Uuid>,
    ) -> Result<Issue> {
        let head = RunService::new(&self.db)
            .newest_head_revision(issue.id)
            .await?;
        let Some(revision) = head else {
            return self.close_with_nothing_published(issue, actor).await;
        };
        // The base only becomes the merged head once the remote has it: a
        // runner moves the base bookmark forward in the mirror and pushes it,
        // and that landing records the new base. Recording it here first would
        // let the next fetch, which still sees the old remote, contradict it.
        if let Some(repo_id) = issue.repo_id {
            RunnerJobService::new(&self.db)
                .queue(
                    repo_id,
                    Some(issue.id),
                    "land",
                    serde_json::json!({ "revision": revision }),
                )
                .await?;
        }
        let merged = Merged::now(Some(revision.clone()));
        let closed = self
            .move_to_as(issue.id, IssueStatus::Done, actor, Some(&merged))
            .await?;
        self.comment(
            issue.id,
            AuthorType::Server,
            None,
            &format!(
                "Merged as {}. There is no pull request on this project, so the head the review looked at is pushed to the base branch.",
                short(&revision)
            ),
            false,
        )
        .await?;
        Ok(closed)
    }

    /// Records a merge GitHub made: the revision it produced becomes the task's
    /// merge and the repository's base, the task closes and says so, and the
    /// mirror fetches. Shared by every person's finish, which reads a merge
    /// back from GitHub, and the Merge button on a pull request, which made it.
    pub(crate) async fn record_github_merge(
        &self,
        issue_id: Uuid,
        repo_id: Uuid,
        merge_revision: &str,
        merged_at: Option<String>,
    ) -> Result<Issue> {
        self.record_merge(issue_id, repo_id, merge_revision, merged_at, None)
            .await
    }

    async fn record_merge(
        &self,
        issue_id: Uuid,
        repo_id: Uuid,
        merge_revision: &str,
        merged_at: Option<String>,
        actor: Option<Uuid>,
    ) -> Result<Issue> {
        let merged = Merged {
            revision: Some(merge_revision.to_string()),
            at: merged_at.unwrap_or_else(db::now_rfc3339),
        };
        let closed = self
            .move_to_as(issue_id, IssueStatus::Done, actor, Some(&merged))
            .await?;
        RepoService::new(&self.db)
            .set_base_revision(repo_id, merge_revision)
            .await?;
        self.comment(
            issue_id,
            AuthorType::Server,
            None,
            &format!(
                "Merged as {} on github. The repository's base is now that revision, so the next task starts from the merge.",
                short(merge_revision)
            ),
            false,
        )
        .await?;
        self.fetch_after_merge(repo_id).await;
        Ok(closed)
    }

    /// Writes the status a move goes to; a move with a merge writes the merge
    /// with it. `false` when a finish found the task already finished.
    pub(crate) async fn write_status(
        &self,
        issue_id: Uuid,
        target: IssueStatus,
        status_before: Option<String>,
        merged: Option<&Merged>,
    ) -> Result<bool> {
        let issues = IssueService::new(&self.db);
        if let Some(merged) = merged {
            return issues
                .finish(issue_id, merged.revision.as_deref(), &merged.at)
                .await;
        }
        issues
            .set_status(issue_id, target.as_str(), status_before, &db::now_rfc3339())
            .await?;
        Ok(true)
    }

    /// A merge moves the base, so the mirror fetches: the next task's checkout
    /// starts from the newest revision instead of the one before the merge. The
    /// merge is already recorded, so a fetch that cannot be queued is logged
    /// rather than reported as a failed merge.
    async fn fetch_after_merge(&self, repo_id: Uuid) {
        if let Err(error) = RunnerJobService::new(&self.db)
            .queue(repo_id, None, "fetch", serde_json::json!({}))
            .await
        {
            tracing::warn!(repo = %repo_id, %error, "could not queue the fetch after a merge");
        }
    }
}

/// Why a declared move to Done stops on a pull request that did not merge,
/// with what the person can do about it.
fn not_merged_refusal(issue: &Issue, number: i64, state: &MergeState) -> String {
    let key = &issue.issue_key;
    if state.state == "open" {
        format!(
            "Pull request #{number} is still open on GitHub. Merge it there, or from Pull requests here, then move {key} to Done again."
        )
    } else {
        format!(
            "Pull request #{number} was closed without merging. Reopen and merge it, or abandon {key}."
        )
    }
}

fn unmerged(state: &MergeState) -> &'static str {
    if state.state == "open" {
        "is still open on GitHub"
    } else {
        "was closed without merging"
    }
}

/// The first twelve characters of a revision, as a comment names it.
fn short(revision: &str) -> &str {
    &revision[..12.min(revision.len())]
}

//! A person's decision on a folder a run asked for, and the task that waits
//! on it.

use super::*;
use crate::services::repos::tool_folders::ToolFolder;
use crate::services::{CommentService, IssueService, RepoService};

impl Engine {
    /// Approve or refuse a folder. When it was the last undecided folder its
    /// run asked for, and the task still waits on that run's question, the
    /// task resumes with every decision as the answer. A failure to resume is
    /// logged; the decision stands.
    pub async fn decide_tool_folder(
        &self,
        id: Uuid,
        user_id: Uuid,
        approve: bool,
    ) -> Result<ToolFolder> {
        let folder = RepoService::new(&self.db)
            .decide_tool_folder(id, user_id, approve)
            .await?;
        if let Err(error) = self.resume_after_folders(&folder, user_id).await {
            tracing::warn!(folder = %folder.id, "resuming after a tool folder decision: {error:#}");
        }
        Ok(folder)
    }

    async fn resume_after_folders(&self, folder: &ToolFolder, user_id: Uuid) -> Result<()> {
        let (Some(run_id), Some(issue_id)) = (folder.asked_by_run, folder.asked_in_issue) else {
            return Ok(());
        };
        if !self.waits_on_question_of(issue_id, run_id).await? {
            return Ok(());
        }
        let repos = RepoService::new(&self.db);
        if !repos.pending_asked_by(run_id).await?.is_empty() {
            return Ok(());
        }
        let decided: Vec<String> = repos
            .tool_folders(folder.repo_id)
            .await?
            .into_iter()
            .filter(|asked| asked.asked_by_run == Some(run_id))
            .map(|asked| format!("`{}`: {}", asked.path, asked.state))
            .collect();
        self.resume_worded_by_server(issue_id, &decided.join("\n"), Some(user_id))
            .await?;
        Ok(())
    }

    /// Whether the task is blocked on a question run `run_id` asked.
    async fn waits_on_question_of(&self, issue_id: Uuid, run_id: Uuid) -> Result<bool> {
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        if issue.status_enum() != IssueStatus::Blocked {
            return Ok(false);
        }
        let Some(pinned) = issue.pinned_comment_id else {
            return Ok(false);
        };
        let comment = CommentService::new(&self.db).find(pinned).await?;
        Ok(comment.is_some_and(|comment| {
            comment.author_type == "agent" && comment.run_id == Some(run_id)
        }))
    }
}

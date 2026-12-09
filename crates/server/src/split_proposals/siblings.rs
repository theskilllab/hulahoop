//! What a sub-task's split is checked against. Its pieces become siblings
//! under the same parent, with the sub-task itself as the first piece, so the
//! parent's room and the first piece's repository are what can refuse it.

use super::{Entry, SUB_TASKS_MAX};
use crate::engine::Engine;
use crate::model::Issue;
use crate::services::{IssueLinkService, IssueService, RepoService};
use anyhow::{bail, Result};

impl Engine {
    /// Refuses a sub-task's split that would leave its parent more than
    /// [`SUB_TASKS_MAX`] unfinished sub-tasks, or whose first entry is not in
    /// the sub-task's repository. Returns the parent; `None`, with nothing
    /// checked, for a task that is no sub-task.
    pub(super) async fn check_sub_task_split(
        &self,
        issue: &Issue,
        entries: &[Entry],
    ) -> Result<Option<Issue>> {
        let links = IssueLinkService::new(&self.db);
        let Some(parent) = links.parent_of(issue.id).await? else {
            return Ok(None);
        };
        let parent = IssueService::new(&self.db).get(parent).await?;
        // Pieces an earlier attempt at the accept filed are among the entries,
        // so they are not counted twice.
        let besides = links
            .unfinished_sub_tasks(parent.id)
            .await?
            .into_iter()
            .filter(|id| *id != issue.id && !entries.iter().any(|e| e.task_id == Some(*id)))
            .count();
        let room = SUB_TASKS_MAX.saturating_sub(besides);
        if entries.len() > room {
            bail!(
                "{} can have at most {SUB_TASKS_MAX} unfinished sub-tasks and has {besides} besides {}, so propose at most {room}",
                parent.issue_key,
                issue.issue_key
            );
        }
        self.check_first_piece_repo(issue, entries).await?;
        Ok(Some(parent))
    }

    /// The first entry is the sub-task itself, so it stays where the sub-task
    /// works.
    async fn check_first_piece_repo(&self, issue: &Issue, entries: &[Entry]) -> Result<()> {
        let (Some(repo_id), Some(first)) = (issue.repo_id, entries.first()) else {
            return Ok(());
        };
        if first.repo_id.is_none_or(|id| id == repo_id) {
            return Ok(());
        }
        let name = RepoService::new(&self.db)
            .find(repo_id)
            .await?
            .map(|repo| repo.name)
            .unwrap_or_default();
        bail!(
            "the first piece is {} itself, which works in `{name}`; put the piece for `{name}` first",
            issue.issue_key
        )
    }
}

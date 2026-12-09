//! When a turn that recorded a split ends: the split becomes a proposal a
//! person decides, or is dropped because the turn was not the one that
//! plans.

use super::{decode, question, Proposed, SUB_TASKS_MAX};
use crate::engine::Engine;
use crate::model::{Issue, Run};
use crate::services::split_proposals::NewSplitProposal;
use crate::services::{RepoService, RunService, SplitProposalService};
use anyhow::{bail, Result};
use hulahoop_core::{AuthorType, IssueEvent};
use std::collections::HashMap;

/// What the turn that ends was, as far as a split cares. The server has no
/// planning step: the planning turn is the one that leaves `plan.md`,
/// changes no files and judges nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Turn {
    Planning,
    LeftNoPlan,
    ChangedFiles,
    Judged,
}

impl Turn {
    /// A turn that was no review, from what it left.
    pub(crate) fn of_work(stored_plan: bool, changed_files: bool) -> Self {
        match (stored_plan, changed_files) {
            (_, true) => Self::ChangedFiles,
            (false, false) => Self::LeftNoPlan,
            (true, false) => Self::Planning,
        }
    }

    fn why_not(self) -> &'static str {
        match self {
            Self::Planning => "",
            Self::LeftNoPlan => "this turn left no plan.md",
            Self::ChangedFiles => "this turn changed files",
            Self::Judged => "this turn judged the work",
        }
    }
}

impl Engine {
    /// Called before a turn hands the task on. A split the turn recorded is
    /// filed as a proposal and the task blocked on it, or dropped with a
    /// comment. Returns whether the handover may go on: never for a parent,
    /// which gets no handover, nor once a proposal is filed.
    pub(crate) async fn settle_split(&self, issue: &Issue, run: &Run, turn: Turn) -> Result<bool> {
        let splits = SplitProposalService::new(&self.db);
        // A completion sent twice filed it already, and handed nothing on.
        if splits.for_run(run.id).await?.is_some() {
            return Ok(false);
        }
        let hands_on = !self.is_parent(issue.id).await?;
        let Some(proposed) = self.recorded_proposal(issue, run).await? else {
            return Ok(hands_on);
        };
        if turn != Turn::Planning {
            self.drop_split(
                issue,
                run,
                &format!(
                    "only the turn that writes the task's plan can, and {}",
                    turn.why_not()
                ),
            )
            .await?;
            return Ok(hands_on);
        }
        if let Err(error) = self.check_still_splittable(issue, &proposed).await {
            self.drop_split(issue, run, &error.to_string()).await?;
            return Ok(hands_on);
        }
        if !self.ask_instead_of_repeating(issue, run, &proposed).await? {
            self.file_split(issue, run, &proposed).await?;
        }
        Ok(false)
    }

    /// The split `run` recorded, in the shared shape.
    async fn recorded_proposal(&self, issue: &Issue, run: &Run) -> Result<Option<Proposed>> {
        let Some(result) = RunService::new(&self.db).turn_result(run.id).await? else {
            return Ok(None);
        };
        let Some(raw) = result.split.as_deref() else {
            return Ok(None);
        };
        let chosen = match result.repo_id {
            Some(id) => RepoService::new(&self.db).find(id).await?,
            None => None,
        };
        let reason = result.repo_reason.unwrap_or_default();
        let chosen = chosen.as_ref().map(|repo| (repo, reason.as_str()));
        Ok(Some(decode(raw, issue, chosen)?))
    }

    /// What the call checked that can have changed since.
    async fn check_still_splittable(&self, issue: &Issue, proposed: &Proposed) -> Result<()> {
        self.check_splittable(issue).await?;
        self.check_sub_task_split(issue, &proposed.entries).await?;
        let kept = self.standing_of(issue.id).await?.kept.len();
        if kept + proposed.entries.len() > SUB_TASKS_MAX {
            bail!("{kept} sub-tasks are kept and {} proposed, more than the {SUB_TASKS_MAX} a task may have", proposed.entries.len());
        }
        Ok(())
    }

    async fn drop_split(&self, issue: &Issue, run: &Run, why: &str) -> Result<()> {
        let agent = self
            .author_name("agent", Some(&run.agent_id.to_string()))
            .await?;
        let note =
            format!("{agent} proposed a split into sub-tasks, but {why}. Nothing was proposed.");
        self.comment(issue.id, AuthorType::Server, None, &note, false)
            .await?;
        Ok(())
    }

    /// Files the proposal, replacing an open one, pins it as the agent's
    /// question and blocks the task until a person decides.
    async fn file_split(&self, issue: &Issue, run: &Run, proposed: &Proposed) -> Result<()> {
        let splits = SplitProposalService::new(&self.db);
        while let Some(open) = splits.open_of(issue.id).await? {
            splits
                .decide(
                    open.id,
                    "dismissed",
                    None,
                    Some("replaced by a newer proposal"),
                )
                .await?;
        }
        let filed = splits
            .create(NewSplitProposal {
                workspace_id: issue.workspace_id,
                issue_id: issue.id,
                run_id: run.id,
                agent_id: run.agent_id,
                reason: &proposed.reason,
                entries: &serde_json::to_string(&proposed.entries)?,
            })
            .await?;
        let text = self.split_question(issue, proposed).await?;
        let comment = self
            .comment_on_run(
                issue.id,
                AuthorType::Agent,
                Some(&run.agent_id.to_string()),
                &text,
                true,
                Some(run.id),
            )
            .await?;
        splits.set_comment(filed.id, comment).await?;
        self.transition(issue.id, IssueEvent::Blocked).await?;
        Ok(())
    }

    /// The question for `proposed`, with repositories named when the project
    /// has several and the sub-tasks kept and replaced when there are any.
    pub(crate) async fn split_question(
        &self,
        issue: &Issue,
        proposed: &Proposed,
    ) -> Result<String> {
        let repos = match issue.project_id {
            Some(project) => RepoService::new(&self.db).of_project(project).await?,
            None => vec![],
        };
        let repo_names: HashMap<_, _> = if repos.len() >= 2 {
            repos.into_iter().map(|repo| (repo.id, repo.name)).collect()
        } else {
            HashMap::new()
        };
        let standing = self.standing_of(issue.id).await?;
        let task_keys: HashMap<_, _> = standing
            .kept
            .iter()
            .map(|sub| (sub.id, sub.issue_key.clone()))
            .collect();
        Ok(question(proposed, &repo_names, &task_keys, &standing))
    }
}

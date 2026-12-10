//! A person accepts a proposed split, which files the sub-tasks under the
//! task, or rejects it, which resumes the task with the reason.

use super::{After, Entry};
use crate::db;
use crate::engine::Engine;
use crate::model::Issue;
use crate::services::split_proposals::SplitProposal;
use crate::services::{IssueLinkService, IssueService, SplitProposalService};
use crate::splits::{and_list, order_sentence};
use crate::tasks::NewIssue;
use anyhow::{bail, Result};
use hulahoop_core::{AuthorType, IssueEvent, IssueStatus};
use uuid::Uuid;

/// What accepting a split did.
pub struct AcceptedSplit {
    /// The task the split was proposed for: now a parent, or, for a
    /// sub-task, the first of the pieces.
    pub task: Issue,
    /// The sub-tasks the split filed, in order; for a sub-task every piece,
    /// the task first.
    pub sub_tasks: Vec<Issue>,
    /// The keys of the sub-tasks it replaced: those that had not started.
    pub cancelled: Vec<String>,
    /// Whether accepting already answered the task's question, as a
    /// sub-task's split does when it resumes the planner.
    pub answered: bool,
}

impl Engine {
    /// Accepts the split proposed for `issue_id`: its sub-tasks are created
    /// under the task in order, unstarted older ones are replaced, and the
    /// task waits as their parent. A sub-task's split files siblings instead
    /// (`pieces.rs`).
    pub async fn accept_split(&self, issue_id: Uuid, by: Uuid) -> Result<AcceptedSplit> {
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        let splits = SplitProposalService::new(&self.db);
        let Some(proposal) = splits.open_of(issue.id).await? else {
            bail!("no split is proposed for {}", issue.issue_key);
        };
        let waiting = issue.status_enum() == IssueStatus::Blocked
            && proposal.comment_id.is_some()
            && issue.pinned_comment_id == proposal.comment_id;
        if !waiting {
            splits
                .decide(
                    proposal.id,
                    "dismissed",
                    Some(by),
                    Some("the task moved on"),
                )
                .await?;
            bail!(
                "{} has moved on since this split was proposed; plan it again",
                issue.issue_key
            );
        }
        let pieces = self.check_pieces(&issue, &proposal).await?;
        if pieces.is_none() {
            self.check_can_have_sub_tasks(&issue).await?;
        }
        if !splits
            .decide(proposal.id, "accepted", Some(by), None)
            .await?
        {
            let state = splits.get(proposal.id).await?.state;
            bail!("that split was already {state}");
        }
        let carried = match pieces {
            Some(pieces) => self.carry_out_pieces(&issue, &proposal, pieces, by).await,
            None => self.carry_out_split(&issue, &proposal, by).await,
        };
        match carried {
            Ok(accepted) => Ok(accepted),
            Err(error) => {
                splits.reopen(proposal.id).await?;
                Err(error)
            }
        }
    }

    /// Rejects the split the task's pinned question proposes, with the
    /// answer the task resumes with as the reason. Nothing else is open to
    /// reject.
    pub(crate) async fn reject_split_on_answer(
        &self,
        issue_id: Uuid,
        answer: &str,
        by: Option<Uuid>,
    ) -> Result<()> {
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        let splits = SplitProposalService::new(&self.db);
        let Some(open) = splits.open_of(issue_id).await? else {
            return Ok(());
        };
        if open.comment_id.is_some() && open.comment_id == issue.pinned_comment_id {
            splits.reject(open.id, by, answer).await?;
        }
        Ok(())
    }

    async fn carry_out_split(
        &self,
        parent: &Issue,
        proposal: &SplitProposal,
        by: Uuid,
    ) -> Result<AcceptedSplit> {
        let mut entries: Vec<Entry> = serde_json::from_str(&proposal.entries)?;
        let created = self.create_split(parent, proposal, &mut entries).await?;
        let linked = self.link_split(&entries).await?;
        let cancelled = self.replace_unstarted(parent, &created).await?;
        self.tell_about_accept(parent, &created, linked, by).await?;
        IssueService::new(&self.db).unpin_comment(parent.id).await?;
        for sub in &created {
            if sub.status_enum() == IssueStatus::Backlog {
                self.transition(sub.id, IssueEvent::Plan).await?;
            }
        }
        // With its question settled, the parent follows its sub-tasks.
        self.follow_sub_tasks(parent.id).await?;
        let issues = IssueService::new(&self.db);
        let mut sub_tasks = Vec::with_capacity(created.len());
        for sub in &created {
            sub_tasks.push(issues.get(sub.id).await?);
        }
        Ok(AcceptedSplit {
            task: issues.get(parent.id).await?,
            sub_tasks,
            cancelled,
            answered: false,
        })
    }

    /// Each entry's sub-task, created unless an earlier attempt did; its id
    /// is written back so a retry creates it once.
    async fn create_split(
        &self,
        parent: &Issue,
        proposal: &SplitProposal,
        entries: &mut [Entry],
    ) -> Result<Vec<Issue>> {
        let issues = IssueService::new(&self.db);
        let mut created = Vec::with_capacity(entries.len());
        for index in 0..entries.len() {
            if let Some(id) = entries[index].task_id {
                created.push(issues.get(id).await?);
                continue;
            }
            let entry = &entries[index];
            let task = self
                .create_issue(NewIssue {
                    workspace_id: Some(parent.workspace_id),
                    project_id: parent.project_id,
                    repo_id: entry.repo_id,
                    milestone_id: parent.milestone_id,
                    priority: Some(parent.priority.clone()),
                    title: entry.title.clone(),
                    body: entry.plan.clone(),
                    ..NewIssue::default()
                })
                .await?;
            IssueLinkService::new(&self.db)
                .place_under(task.id, parent.id, &db::now_rfc3339())
                .await?;
            entries[index].task_id = Some(task.id);
            SplitProposalService::new(&self.db)
                .set_entries(proposal.id, &serde_json::to_string(&entries)?)
                .await?;
            created.push(task);
        }
        Ok(created)
    }

    /// The `after` links the entries ask for. Whether any was made.
    pub(super) async fn link_split(&self, entries: &[Entry]) -> Result<bool> {
        let links = IssueLinkService::new(&self.db);
        let now = db::now_rfc3339();
        let mut linked = false;
        for entry in entries {
            let Some(task) = entry.task_id else { continue };
            for after in &entry.after {
                let before = match after {
                    After::Position { position } => {
                        entries.get(position - 1).and_then(|entry| entry.task_id)
                    }
                    After::Task { task } => Some(*task),
                };
                if let Some(before) = before {
                    links.add_after(task, before, &now).await?;
                    linked = true;
                }
            }
        }
        Ok(linked)
    }

    /// Cancels the parent's sub-tasks that never started, other than those
    /// just created, which exist first so the parent cannot finish between.
    async fn replace_unstarted(&self, parent: &Issue, created: &[Issue]) -> Result<Vec<String>> {
        let unstarted = IssueLinkService::new(&self.db)
            .unstarted_sub_tasks(parent.id)
            .await?;
        let issues = IssueService::new(&self.db);
        let reason = format!("replaced when {} was planned again", parent.issue_key);
        let mut cancelled = Vec::new();
        for id in unstarted {
            if created.iter().any(|sub| sub.id == id) {
                continue;
            }
            issues.set_abandon_reason(id, &reason).await?;
            self.comment(
                id,
                AuthorType::Server,
                None,
                &format!("Cancelled: {reason}."),
                false,
            )
            .await?;
            self.transition(id, IssueEvent::Abandon).await?;
            cancelled.push(issues.get(id).await?.issue_key);
        }
        Ok(cancelled)
    }

    /// One Server comment on the parent and one on each new sub-task.
    async fn tell_about_accept(
        &self,
        parent: &Issue,
        created: &[Issue],
        linked: bool,
        by: Uuid,
    ) -> Result<()> {
        let person = self.author_name("human", Some(&by.to_string())).await?;
        let keys: Vec<String> = created.iter().map(|sub| sub.issue_key.clone()).collect();
        let order = if linked {
            format!(" {}", order_sentence(&keys))
        } else {
            String::new()
        };
        let note = format!(
            "{person} accepted the split into {}. This task is now their parent: it gets no run and finishes when the last of them merges.{order}",
            and_list(&keys)
        );
        self.comment(parent.id, AuthorType::Server, None, &note, false)
            .await?;
        let told = format!("Part of {}.{order}", parent.issue_key);
        for sub in created {
            self.comment(sub.id, AuthorType::Server, None, &told, false)
                .await?;
        }
        Ok(())
    }
}

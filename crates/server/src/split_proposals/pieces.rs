//! Accepting a sub-task's split. Sub-tasks are one level deep, so the pieces
//! become siblings under the same parent, in the sub-task's place: the
//! sub-task itself is the first piece and narrows to it, the others are new
//! tasks right after it, and its planner is asked to plan the first piece.

use super::{AcceptedSplit, Entry};
use crate::db;
use crate::engine::{AnswerReading, Engine};
use crate::model::Issue;
use crate::services::issues::TextField;
use crate::services::split_proposals::SplitProposal;
use crate::services::{IssueLinkService, IssueService, SplitProposalService};
use crate::splits::{and_list, order_sentence};
use crate::tasks::NewIssue;
use anyhow::{anyhow, Result};
use hulahoop_core::{resume_to, AuthorType, IssueStatus};
use uuid::Uuid;

/// What a sub-task's accepted split needs that the guard settled.
pub(super) struct Pieces {
    /// The sub-task's parent, which the pieces join.
    parent: Issue,
    /// The status the new pieces take.
    status: IssueStatus,
}

/// A sub-task's split once its pieces exist.
struct Filed<'a> {
    task: &'a Issue,
    parent: &'a Issue,
    entries: &'a [Entry],
    /// The pieces after the first, in order.
    new: &'a [Issue],
}

impl Filed<'_> {
    fn keys(&self) -> Vec<String> {
        let mut keys = vec![self.task.issue_key.clone()];
        keys.extend(self.new.iter().map(|piece| piece.issue_key.clone()));
        keys
    }

    fn new_keys(&self) -> Vec<String> {
        self.new
            .iter()
            .map(|piece| piece.issue_key.clone())
            .collect()
    }
}

impl Engine {
    /// For a sub-task, what must still hold before its split is accepted: its
    /// work has not started, its parent has room, and it has a status to
    /// return to. `None` for a task that is no sub-task.
    pub(super) async fn check_pieces(
        &self,
        issue: &Issue,
        proposal: &SplitProposal,
    ) -> Result<Option<Pieces>> {
        if IssueLinkService::new(&self.db)
            .parent_of(issue.id)
            .await?
            .is_none()
        {
            return Ok(None);
        }
        self.check_splittable(issue).await?;
        let entries: Vec<Entry> = serde_json::from_str(&proposal.entries)?;
        let Some(parent) = self.check_sub_task_split(issue, &entries).await? else {
            return Ok(None);
        };
        let returns_to = resume_to(
            issue
                .status_before_blocked
                .as_deref()
                .and_then(IssueStatus::parse),
        )
        .ok_or_else(|| {
            anyhow!("this task has no status to return to; move it where it should go instead")
        })?;
        // A piece left in Backlog holds no later sibling back.
        let status = match returns_to {
            IssueStatus::Backlog => IssueStatus::Todo,
            other => other,
        };
        Ok(Some(Pieces { parent, status }))
    }

    /// Files the pieces after the sub-task, narrows it to the first, and
    /// resumes its planner.
    pub(super) async fn carry_out_pieces(
        &self,
        task: &Issue,
        proposal: &SplitProposal,
        pieces: Pieces,
        by: Uuid,
    ) -> Result<AcceptedSplit> {
        let links = IssueLinkService::new(&self.db);
        let mut entries: Vec<Entry> = serde_json::from_str(&proposal.entries)?;
        entries[0].task_id = Some(task.id);
        SplitProposalService::new(&self.db)
            .set_entries(proposal.id, &serde_json::to_string(&entries)?)
            .await?;
        // Read before any link is made: those the split adds are not what
        // waited for the task.
        let waited_for = links.direct(task.id, true).await?;
        let waiting = links.direct(task.id, false).await?;
        let new = self
            .file_pieces(task, &pieces.parent, proposal, &mut entries)
            .await?;
        let chose = self.give_first_piece_repo(task, &entries[0]).await?;
        let linked = self.link_split(&entries).await?;
        let filed = Filed {
            task,
            parent: &pieces.parent,
            entries: &entries,
            new: &new,
        };
        self.copy_after_links(&filed, &waited_for, &waiting).await?;
        self.narrow_to_first_piece(&filed, by).await?;
        self.tell_new_pieces(&filed, linked).await?;
        for piece in &new {
            self.move_to(piece.id, pieces.status).await?;
        }
        self.resume_answered_with(
            task.id,
            &planner_answer(&filed),
            Some(by),
            AnswerReading::UNREMEMBERED,
        )
        .await?;
        self.follow_family(task.id).await;
        if chose {
            self.start_if_free(&links.released_by(task.id).await?).await;
        }
        let issues = IssueService::new(&self.db);
        let mut sub_tasks = vec![issues.get(task.id).await?];
        for piece in &new {
            sub_tasks.push(issues.get(piece.id).await?);
        }
        Ok(AcceptedSplit {
            task: sub_tasks[0].clone(),
            sub_tasks,
            cancelled: vec![],
            answered: true,
        })
    }

    /// Entries 2..n as new sub-tasks of the parent, each right after the one
    /// before it, created unless an earlier attempt did.
    async fn file_pieces(
        &self,
        task: &Issue,
        parent: &Issue,
        proposal: &SplitProposal,
        entries: &mut [Entry],
    ) -> Result<Vec<Issue>> {
        let issues = IssueService::new(&self.db);
        let links = IssueLinkService::new(&self.db);
        let mut previous = task.id;
        let mut new = Vec::with_capacity(entries.len() - 1);
        for index in 1..entries.len() {
            let piece = match entries[index].task_id {
                Some(id) => issues.get(id).await?,
                None => self.create_piece(parent, &entries[index]).await?,
            };
            links
                .place_after(piece.id, parent.id, previous, &db::now_rfc3339())
                .await?;
            entries[index].task_id = Some(piece.id);
            SplitProposalService::new(&self.db)
                .set_entries(proposal.id, &serde_json::to_string(&entries)?)
                .await?;
            previous = piece.id;
            new.push(piece);
        }
        Ok(new)
    }

    async fn create_piece(&self, parent: &Issue, entry: &Entry) -> Result<Issue> {
        self.create_issue(NewIssue {
            workspace_id: Some(parent.workspace_id),
            project_id: parent.project_id,
            repo_id: entry.repo_id,
            milestone_id: parent.milestone_id,
            priority: Some(parent.priority.clone()),
            title: entry.title.clone(),
            body: entry.plan.clone(),
            ..NewIssue::default()
        })
        .await
    }

    /// A sub-task with no repository yet works where its entry says. No
    /// agent chose it, so no choice is recorded. Returns whether it wrote
    /// one, as siblings that waited for the choice may now start.
    async fn give_first_piece_repo(&self, task: &Issue, first: &Entry) -> Result<bool> {
        if task.repo_id.is_some() || first.repo_id.is_none() {
            return Ok(false);
        }
        let mut connection = self.db.pool.acquire().await?;
        IssueService::set_repo_in(&mut connection, task.id, first.repo_id, &db::now_rfc3339())
            .await?;
        Ok(true)
    }

    /// What the task waited for, each new piece waits for; what waited for
    /// the task waits for every piece.
    async fn copy_after_links(
        &self,
        filed: &Filed<'_>,
        waited_for: &[Issue],
        waiting: &[Issue],
    ) -> Result<()> {
        let links = IssueLinkService::new(&self.db);
        let now = db::now_rfc3339();
        let is_piece = |id: Uuid| filed.new.iter().any(|piece| piece.id == id);
        for piece in filed.new {
            for before in waited_for.iter().filter(|before| !is_piece(before.id)) {
                links.add_after(piece.id, before.id, &now).await?;
            }
            for after in waiting.iter().filter(|after| !is_piece(after.id)) {
                links.add_after(after.id, piece.id, &now).await?;
            }
        }
        Ok(())
    }

    /// Keeps the task's title and description in a comment that names the
    /// pieces, then narrows the task to the first entry. A retry that finds
    /// it narrowed writes nothing.
    async fn narrow_to_first_piece(&self, filed: &Filed<'_>, by: Uuid) -> Result<()> {
        let first = &filed.entries[0];
        let task = filed.task;
        if task.title == first.title && task.body == first.plan {
            return Ok(());
        }
        let person = self.author_name("human", Some(&by.to_string())).await?;
        let note = format!(
            "{person} accepted the split of this task into {}, in that order under {}. This task is now the first piece. Its title and description before the split:\n\n**{}**\n\n{}",
            and_list(&filed.keys()),
            filed.parent.issue_key,
            task.title,
            task.body
        );
        self.comment(task.id, AuthorType::Server, None, &note, false)
            .await?;
        let issues = IssueService::new(&self.db);
        issues
            .set_text(task.id, TextField::Title, &first.title)
            .await?;
        issues.set_text(task.id, TextField::Body, &first.plan).await
    }

    /// One Server comment on each new piece: where it was split from, with
    /// which others, and its parent.
    async fn tell_new_pieces(&self, filed: &Filed<'_>, linked: bool) -> Result<()> {
        let order = if linked {
            format!(" {}", order_sentence(&filed.keys()))
        } else {
            String::new()
        };
        for piece in filed.new {
            let others: Vec<String> = filed
                .new_keys()
                .into_iter()
                .filter(|key| *key != piece.issue_key)
                .collect();
            let with = if others.is_empty() {
                String::new()
            } else {
                format!(", with {}", and_list(&others))
            };
            let note = format!(
                "Split from {}{with}. Part of {}.{order}",
                filed.task.issue_key, filed.parent.issue_key
            );
            self.comment(piece.id, AuthorType::Server, None, &note, false)
                .await?;
        }
        Ok(())
    }
}

/// The answer the sub-task's planner reads: what it now is, and that its plan
/// is for that piece only.
fn planner_answer(filed: &Filed<'_>) -> String {
    format!(
        "Accepted. This task is now the first piece: \"{}\". The other pieces are {}, filed after it under {}. Its description is now that piece's. Write the plan for this piece only; it replaces the plan of the whole.",
        filed.entries[0].title,
        and_list(&filed.new_keys()),
        filed.parent.issue_key
    )
}

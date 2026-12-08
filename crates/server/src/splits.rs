//! Work that spans repositories is split into linked tasks, one per
//! repository. A turn that chooses its repository lists the others through
//! `choose_repository`; when the choice is applied, the task becomes their
//! parent and one sub-task is filed per repository, the chosen one included.
//!
//! Links are general, between two tasks, in `issue_links`: `after` (the task
//! merges after the linked one) and `part_of` (the task is a sub-task of the
//! linked one). Nothing in them names a repository, and a task's place in the
//! merge order is derived from the chain of `after` links, never stored.

use crate::db;
use crate::engine::Engine;
use crate::model::{Issue, Repo, Run};
use crate::services::issue_links::Member;
pub use crate::services::issue_links::Sibling;
use crate::services::IssueService;
use crate::services::{IssueLinkService, RepoService, RunService};
use crate::tasks::NewIssue;
use anyhow::{bail, Result};
use hulahoop_core::{AuthorType, IssueEvent};
use serde::{Deserialize, Serialize};
use std::iter;
use uuid::Uuid;

/// How many other repositories one call may list.
const OTHERS_MAX: usize = 8;
/// The largest part of a plan an entry may carry, in bytes.
const PLAN_MAX_BYTES: usize = 65536;
/// The longest title an entry may give, in characters.
const TITLE_MAX: usize = 200;

/// Whether another repository's change merges before or after this task's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Merge {
    Before,
    After,
}

impl Merge {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "before" => Some(Self::Before),
            "after" => Some(Self::After),
            _ => None,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Before => "before",
            Self::After => "after",
        }
    }
}

/// One `others` entry as a turn gave it.
#[derive(Debug, Clone)]
pub(crate) struct OtherEntry {
    pub repository: String,
    pub plan: String,
    pub merge: Merge,
    pub title: Option<String>,
}

/// One entry as recorded in `run_turn_results.split`.
#[derive(Debug, Serialize, Deserialize)]
struct Recorded {
    repo_id: Uuid,
    title: String,
    plan: String,
    merge: Merge,
}

#[derive(Debug, Serialize, Deserialize)]
struct Split {
    others: Vec<Recorded>,
}

/// The entries checked against the project's repositories, as stored in
/// `run_turn_results.split`; `None` for no entries. `chosen` is the
/// repository the call chooses for this task.
pub(crate) fn recorded_split(
    issue: &Issue,
    repos: &[Repo],
    chosen: &Repo,
    others: &[OtherEntry],
) -> Result<Option<String>> {
    if others.len() > OTHERS_MAX {
        bail!("list at most {OTHERS_MAX} other repositories");
    }
    let mut checked: Vec<Recorded> = Vec::with_capacity(others.len());
    for entry in others {
        let wanted = entry.repository.trim();
        let Some(repo) = repos.iter().find(|r| r.name.eq_ignore_ascii_case(wanted)) else {
            let names: Vec<&str> = repos
                .iter()
                .filter(|r| r.id != chosen.id)
                .map(|r| r.name.as_str())
                .collect();
            bail!(
                "no repository named \"{wanted}\" in this project. List only: {}",
                names.join(", ")
            );
        };
        if repo.id == chosen.id {
            bail!(
                "`{}` is the repository this task works in; list only the others",
                repo.name
            );
        }
        if checked.iter().any(|seen| seen.repo_id == repo.id) {
            bail!(
                "`{}` is listed twice; give each repository once, with its whole part of the plan",
                repo.name
            );
        }
        if entry.plan.trim().is_empty() {
            bail!("the entry for `{}` needs its part of the plan", repo.name);
        }
        if entry.plan.len() > PLAN_MAX_BYTES {
            bail!(
                "the plan for `{}` is over {PLAN_MAX_BYTES} bytes; shorten it",
                repo.name
            );
        }
        let title = match entry.title.as_deref().map(str::trim) {
            Some(title) if title.chars().count() > TITLE_MAX => bail!(
                "the title for `{}` is over {TITLE_MAX} characters",
                repo.name
            ),
            Some(title) if !title.is_empty() => title.to_string(),
            _ => format!("{} ({})", issue.title, repo.name),
        };
        checked.push(Recorded {
            repo_id: repo.id,
            title,
            plan: entry.plan.clone(),
            merge: entry.merge,
        });
    }
    if checked.is_empty() {
        return Ok(None);
    }
    Ok(Some(serde_json::to_string(&Split { others: checked })?))
}

/// `a`, `a and b`, `a, b and c`.
fn and_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [only] => only.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// `Merge order: SHP-2, then SHP-1.`
fn order_sentence(keys: &[String]) -> String {
    format!("Merge order: {}.", keys.join(", then "))
}

/// One line of the pull request note, without its number.
fn note_line(member: &Sibling, own: bool) -> String {
    let repo = member
        .repo_name
        .as_deref()
        .map(|name| format!(" · `{name}`"))
        .unwrap_or_default();
    if own {
        return format!("**This pull request**{repo}");
    }
    let pull = member.pr_url.as_deref().unwrap_or("no pull request yet");
    let standing = match (member.settled, member.status.as_str()) {
        (false, _) => "",
        (true, "cancelled") => " · cancelled",
        (true, _) => " · merged",
    };
    format!("{}{repo} · {pull}{standing}", member.key)
}

impl Engine {
    /// The root of the split `issue_id` is in: the task it was split from, or
    /// itself when another task was split from it. `None` outside a split.
    async fn split_root(&self, issue_id: Uuid) -> Result<Option<Uuid>> {
        let links = IssueLinkService::new(&self.db);
        let from = links.parent_of(issue_id).await?;
        if from.is_some() {
            return Ok(from);
        }
        let origin = links.has_sub_tasks(issue_id).await?;
        Ok(origin.then_some(issue_id))
    }

    /// Whether the task is already part of a split.
    pub(crate) async fn in_split(&self, issue_id: Uuid) -> Result<bool> {
        Ok(self.split_root(issue_id).await?.is_some())
    }

    /// Every member of the split the task is in, the task included, in merge
    /// order with positions from 1. Empty outside a split, and when no `after`
    /// link joins two members: sub-tasks a person made have no merge order
    /// until one is given.
    async fn split_members(&self, issue_id: Uuid) -> Result<Vec<Sibling>> {
        let Some(root) = self.split_root(issue_id).await? else {
            return Ok(vec![]);
        };
        let links = IssueLinkService::new(&self.db);
        let rows = links.members(root).await?;
        let ids: Vec<Uuid> = rows.iter().map(|row| row.sibling.id).collect();
        let mut ranked = Vec::with_capacity(rows.len());
        for Member {
            sibling: member,
            created_at,
        } in rows
        {
            let before = links.reach(member.id, true).await?;
            let count = before.iter().filter(|id| ids.contains(id)).count();
            ranked.push((count, created_at, member));
        }
        if ranked.iter().all(|(count, _, _)| *count == 0) {
            return Ok(vec![]);
        }
        ranked.sort_by(|a, b| (a.0, &a.1, a.2.id).cmp(&(b.0, &b.1, b.2.id)));
        Ok(ranked
            .into_iter()
            .enumerate()
            .map(|(index, (_, _, mut member))| {
                member.merge_order = index as i64 + 1;
                member
            })
            .collect())
    }

    /// The task's own position and the other members in merge order.
    /// `(None, vec![])` when the task is not in a split.
    pub async fn split_of(&self, issue_id: Uuid) -> Result<(Option<i64>, Vec<Sibling>)> {
        let members = self.split_members(issue_id).await?;
        let own = members
            .iter()
            .find(|member| member.id == issue_id)
            .map(|member| member.merge_order);
        let siblings = members
            .into_iter()
            .filter(|member| member.id != issue_id)
            .collect();
        Ok((own, siblings))
    }

    /// The note a split task's pull request description starts with; `None`
    /// when the task has no siblings.
    pub async fn merge_order_note(&self, issue_id: Uuid) -> Result<Option<String>> {
        let members = self.split_members(issue_id).await?;
        if members.len() < 2 {
            return Ok(None);
        }
        let lines: Vec<String> = members
            .iter()
            .map(|member| {
                let line = note_line(member, member.id == issue_id);
                format!("{}. {line}", member.merge_order)
            })
            .collect();
        Ok(Some(format!(
            "**Merge order.** This change is split across repositories. Merge in this order:\n\n{}\n",
            lines.join("\n")
        )))
    }

    /// Makes `issue_id` the parent of a split its turn chose: one sub-task
    /// per repository, the chosen one included, in merge order and joined by
    /// `after` links. The chosen repository's sub-task goes to To do, so the
    /// work goes on there. Idempotent: a sub-task that exists is not filed
    /// again, so a retried completion finishes an interrupted split.
    pub(crate) async fn apply_split(&self, issue_id: Uuid, run: &Run) -> Result<()> {
        let Some(result) = RunService::new(&self.db).turn_result(run.id).await? else {
            return Ok(());
        };
        let (Some(raw), Some(chosen)) = (result.split.as_deref(), result.repo_id) else {
            return Ok(());
        };
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        let links = IssueLinkService::new(&self.db);
        if links.parent_of(issue.id).await?.is_some() {
            return Ok(());
        }
        let split: Split = serde_json::from_str(raw)?;
        let mut filed: Vec<(Uuid, String, String, bool)> = Vec::new();
        let mut own = None;
        for entry in merge_order(chosen, split) {
            let own_entry = entry.repo_id == chosen;
            let Some(sub) = self.follow_up_for(&issue, &entry, own_entry).await? else {
                continue;
            };
            if own_entry {
                own = Some((sub.0, sub.1.clone(), sub.3));
            }
            filed.push(sub);
        }
        let now = db::now_rfc3339();
        for pair in filed.windows(2) {
            links.add_after(pair[1].0, pair[0].0, &now).await?;
        }
        if !filed.iter().any(|(_, _, _, new)| *new) {
            return Ok(());
        }
        self.tell_about_split(&issue, &filed, own.as_ref().map(|own| own.1.as_str()))
            .await?;
        if let Some((own, _, true)) = own {
            self.transition(own, IssueEvent::Plan).await?;
        }
        Ok(())
    }

    /// The sub-task of `entry`: `(id, key, repository name, filed now)`.
    /// Filed when missing; `None` when its repository is gone. The chosen
    /// repository's (`own`) carries no plan of its own: the parent's goal
    /// and plan reach its runs as `part_of`.
    async fn follow_up_for(
        &self,
        issue: &Issue,
        entry: &Recorded,
        own: bool,
    ) -> Result<Option<(Uuid, String, String, bool)>> {
        let Some(repo) = RepoService::new(&self.db)
            .find(entry.repo_id)
            .await?
            .map(|repo| repo.name)
        else {
            return Ok(None);
        };
        let existing = IssueLinkService::new(&self.db)
            .split_for_repo(issue.id, entry.repo_id)
            .await?;
        if let Some((id, key)) = existing {
            return Ok(Some((id, key, repo, false)));
        }
        let (title, body) = if own {
            (
                format!("{} ({repo})", issue.title),
                format!(
                    "The part of {} that belongs in `{repo}`. The goal and the plan are the parent's; this run's input carries them as `part_of`.",
                    issue.issue_key
                ),
            )
        } else {
            (entry.title.clone(), entry.plan.clone())
        };
        let task = self
            .create_issue(NewIssue {
                workspace_id: Some(issue.workspace_id),
                project_id: issue.project_id,
                repo_id: Some(entry.repo_id),
                milestone_id: issue.milestone_id,
                priority: Some(issue.priority.clone()),
                title,
                body,
                ..Default::default()
            })
            .await?;
        IssueLinkService::new(&self.db)
            .place_under(task.id, issue.id, &db::now_rfc3339())
            .await?;
        Ok(Some((task.id, task.issue_key, repo, true)))
    }

    /// One Server comment on the parent and one on each sub-task filed now.
    async fn tell_about_split(
        &self,
        parent: &Issue,
        filed: &[(Uuid, String, String, bool)],
        own: Option<&str>,
    ) -> Result<()> {
        let keys: Vec<String> = filed.iter().map(|(_, key, _, _)| key.clone()).collect();
        let order = order_sentence(&keys);
        let parts: Vec<String> = filed
            .iter()
            .map(|(_, key, repo, _)| format!("{key} for `{repo}`"))
            .collect();
        let note = format!(
            "Split by repository into {}. This task is now their parent: it gets no run and finishes when the last of them merges. {}{order}",
            and_list(&parts),
            where_they_are(own, filed.len())
        );
        self.comment(parent.id, AuthorType::Server, None, &note, false)
            .await?;
        let follow = format!("Part of {}, split by repository. {order}", parent.issue_key);
        for (task, _, _, new) in filed {
            if *new {
                self.comment(*task, AuthorType::Server, None, &follow, false)
                    .await?;
            }
        }
        Ok(())
    }
}

/// The split's entries in merge order: those that merge before the chosen
/// repository, an entry for the chosen repository, then those after it.
fn merge_order(chosen: Uuid, split: Split) -> Vec<Recorded> {
    let (before, after): (Vec<Recorded>, Vec<Recorded>) = split
        .others
        .into_iter()
        .partition(|entry| entry.merge == Merge::Before);
    let own = Recorded {
        repo_id: chosen,
        title: String::new(),
        plan: String::new(),
        merge: Merge::After,
    };
    before
        .into_iter()
        .chain(iter::once(own))
        .chain(after)
        .collect()
}

/// Where the sub-tasks stand after the split, for the parent's note.
fn where_they_are(own: Option<&str>, count: usize) -> String {
    let Some(own) = own else {
        return String::new();
    };
    if count == 2 {
        return format!(
            "{own} is in To do; the other is in the backlog, start it when you are ready. "
        );
    }
    if count < 2 {
        return format!("{own} is in To do. ");
    }
    format!("{own} is in To do; the others are in the backlog, start them when you are ready. ")
}

#[cfg(test)]
mod tests {
    use super::{and_list, note_line, order_sentence, Sibling};
    use uuid::Uuid;

    fn member(status: &str, settled: bool, pr_url: Option<&str>) -> Sibling {
        Sibling {
            id: Uuid::now_v7(),
            key: "SHP-2".into(),
            title: "Web".into(),
            status: status.into(),
            repo_name: Some("web".into()),
            merge_order: 1,
            pr_number: None,
            pr_url: pr_url.map(Into::into),
            settled,
        }
    }

    #[test]
    fn lists_read_as_sentences() {
        let keys = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(and_list(&keys(&["a"])), "a");
        assert_eq!(and_list(&keys(&["a", "b", "c"])), "a, b and c");
        assert_eq!(
            order_sentence(&keys(&["SHP-2", "SHP-1"])),
            "Merge order: SHP-2, then SHP-1."
        );
    }

    #[test]
    fn a_note_line_says_how_the_sibling_stands() {
        assert_eq!(
            note_line(&member("backlog", false, None), false),
            "SHP-2 · `web` · no pull request yet"
        );
        assert_eq!(
            note_line(&member("done", true, Some("https://x/pull/9")), false),
            "SHP-2 · `web` · https://x/pull/9 · merged"
        );
        assert_eq!(
            note_line(&member("cancelled", true, None), false),
            "SHP-2 · `web` · no pull request yet · cancelled"
        );
        let mut own = member("in_review", false, None);
        own.repo_name = None;
        assert_eq!(note_line(&own, true), "**This pull request**");
    }
}

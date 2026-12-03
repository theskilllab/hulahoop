//! Work that spans repositories is split into linked tasks, one per
//! repository. A turn that chooses its repository lists the others through
//! `choose_repository`; when the choice is applied, one backlog task is filed
//! per other repository and the tasks are linked.
//!
//! Links are general, between two tasks, in `issue_links`: `after` (the task
//! merges after the linked one) and `split_from` (the task was split from the
//! linked one). Nothing in them names a repository, and a task's place in the
//! merge order is derived from the chain of `after` links, never stored.

use crate::db;
use crate::engine::Engine;
use crate::model::{Issue, Repo, Run};
use crate::services::issue_links::Member;
pub use crate::services::issue_links::Sibling;
use crate::services::IssueService;
use crate::services::{IssueLinkService, RepoService};
use crate::tasks::NewIssue;
use anyhow::{bail, Result};
use hulahoop_core::AuthorType;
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
        let from = links.split_from(issue_id).await?;
        if from.is_some() {
            return Ok(from);
        }
        let origin = links.has_splits(issue_id).await?;
        Ok(origin.then_some(issue_id))
    }

    /// Whether the task is already part of a split.
    pub(crate) async fn in_split(&self, issue_id: Uuid) -> Result<bool> {
        Ok(self.split_root(issue_id).await?.is_some())
    }

    /// Keys of the unsettled tasks before (`true`) or after (`false`) the
    /// task in the merge order, oldest first.
    pub async fn merge_keys(&self, issue_id: Uuid, before: bool) -> Result<Vec<String>> {
        IssueLinkService::new(&self.db)
            .unsettled_keys(issue_id, before)
            .await
    }

    /// Every member of the split the task is in, the task included, in merge
    /// order with positions from 1. Empty outside a split.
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

    /// Files the tasks a turn of `issue_id` split off and links them, once the
    /// repository it chose is the task's. Idempotent: a follow-up that exists
    /// is not filed again, so a retried completion finishes an interrupted
    /// split.
    pub(crate) async fn apply_split(&self, issue_id: Uuid, run: &Run) -> Result<()> {
        let Some(result) = self.turn_result(run.id).await? else {
            return Ok(());
        };
        let Some(raw) = result.split.as_deref() else {
            return Ok(());
        };
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        if issue.repo_id.is_none() || issue.repo_id != result.repo_id {
            return Ok(());
        }
        let from = IssueLinkService::new(&self.db)
            .split_from(issue.id)
            .await?
            .is_some();
        if from {
            return Ok(());
        }
        let split: Split = serde_json::from_str(raw)?;
        let (mut before, mut after) = (Vec::new(), Vec::new());
        let mut created: Vec<(Uuid, String, String)> = Vec::new();
        for entry in &split.others {
            let Some((task, key, repo, new)) = self.follow_up_for(&issue, entry).await? else {
                continue;
            };
            if new {
                created.push((task, key.clone(), repo));
            }
            match entry.merge {
                Merge::Before => before.push((task, key)),
                Merge::After => after.push((task, key)),
            }
        }
        let order: Vec<(Uuid, String)> = before
            .into_iter()
            .chain(iter::once((issue.id, issue.issue_key.clone())))
            .chain(after)
            .collect();
        let now = db::now_rfc3339();
        for pair in order.windows(2) {
            self.link(pair[1].0, pair[0].0, "after", &now).await?;
        }
        if created.is_empty() {
            return Ok(());
        }
        let keys: Vec<String> = order.iter().map(|(_, key)| key.clone()).collect();
        self.tell_about_split(&issue, &created, &keys).await
    }

    /// The follow-up of `entry`: `(id, key, repository name, filed now)`.
    /// Filed when missing; `None` when its repository is gone.
    async fn follow_up_for(
        &self,
        issue: &Issue,
        entry: &Recorded,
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
        let task = self
            .create_issue(NewIssue {
                workspace_id: Some(issue.workspace_id),
                project_id: issue.project_id,
                repo_id: Some(entry.repo_id),
                milestone_id: issue.milestone_id,
                priority: Some(issue.priority.clone()),
                title: entry.title.clone(),
                body: entry.plan.clone(),
                ..Default::default()
            })
            .await?;
        self.link(task.id, issue.id, "split_from", &db::now_rfc3339())
            .await?;
        Ok(Some((task.id, task.issue_key, repo, true)))
    }

    async fn link(&self, issue_id: Uuid, linked_id: Uuid, kind: &str, now: &str) -> Result<()> {
        IssueLinkService::new(&self.db)
            .link(issue_id, linked_id, kind, now)
            .await
    }

    /// One Server comment on the origin and one on each task filed now.
    async fn tell_about_split(
        &self,
        origin: &Issue,
        created: &[(Uuid, String, String)],
        keys: &[String],
    ) -> Result<()> {
        let own_repo = match origin.repo_id {
            Some(repo_id) => RepoService::new(&self.db)
                .find(repo_id)
                .await?
                .map(|repo| repo.name)
                .unwrap_or_default(),
            None => String::new(),
        };
        let order = order_sentence(keys);
        let filed: Vec<String> = created
            .iter()
            .map(|(_, key, repo)| format!("{key} for `{repo}`"))
            .collect();
        let them = if created.len() == 1 { "it" } else { "them" };
        let note = format!(
            "Split by repository. This task works in `{own_repo}`. Created {} in the backlog; start {them} when you are ready. {order}",
            and_list(&filed)
        );
        self.comment(origin.id, AuthorType::Server, None, &note, false)
            .await?;
        let follow = format!(
            "Split off {} (`{own_repo}`). The description is that task's plan for this repository: a starting point, to be planned again here. {order}",
            origin.issue_key
        );
        for (task, _, _) in created {
            self.comment(*task, AuthorType::Server, None, &follow, false)
                .await?;
        }
        Ok(())
    }

    /// Takes a task out of every link: the `after` chain is bridged around it
    /// first, so the task after it still waits on the one before it.
    pub(crate) async fn unlink_issue(&self, issue_id: Uuid) -> Result<()> {
        IssueLinkService::new(&self.db).unlink(issue_id).await
    }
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

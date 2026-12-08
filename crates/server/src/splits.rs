//! Work that spans repositories is split into linked tasks, one per
//! repository. A turn that chooses its repository lists the others through
//! `choose_repository`; the split is proposed as any other (see
//! `split_proposals.rs`), and once a person accepts it the task is their
//! parent with one sub-task per repository, the chosen one included.
//!
//! Links are general, between two tasks, in `issue_links`: `after` (the task
//! merges after the linked one) and `part_of` (the task is a sub-task of the
//! linked one). Nothing in them names a repository, and a task's place in the
//! merge order is derived from the chain of `after` links, never stored.

use crate::engine::Engine;
use crate::model::{Issue, Repo};
use crate::services::issue_links::Member;
pub use crate::services::issue_links::Sibling;
use crate::services::IssueLinkService;
use crate::split_proposals::{from_choice, Other};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// How many other repositories one call may list: the sub-task cap less the
/// chosen repository's own sub-task.
const OTHERS_MAX: usize = 7;
/// The largest part of a plan an entry may carry, in bytes.
pub(crate) const PLAN_MAX_BYTES: usize = 65536;
/// The longest title an entry may give, in characters.
pub(crate) const TITLE_MAX: usize = 200;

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

/// The entries checked against the project's repositories, as the split
/// stored in `run_turn_results.split`; `None` for no entries. `chosen` is the
/// repository the call chooses for this task, `reason` why.
pub(crate) fn recorded_split(
    issue: &Issue,
    repos: &[Repo],
    chosen: &Repo,
    reason: &str,
    others: &[OtherEntry],
) -> Result<Option<String>> {
    if others.len() > OTHERS_MAX {
        bail!("list at most {OTHERS_MAX} other repositories");
    }
    let mut checked: Vec<Other> = Vec::with_capacity(others.len());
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
        checked.push(Other {
            repo_id: repo.id,
            title,
            plan: entry.plan.clone(),
            merge: entry.merge,
        });
    }
    if checked.is_empty() {
        return Ok(None);
    }
    let proposed = from_choice(issue, chosen, reason, checked);
    Ok(Some(serde_json::to_string(&proposed)?))
}

/// `a`, `a and b`, `a, b and c`.
pub(crate) fn and_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [only] => only.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// `Merge order: SHP-2, then SHP-1.`
pub(crate) fn order_sentence(keys: &[String]) -> String {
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

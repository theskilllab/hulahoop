//! `propose_split`: what a turn may propose, checked when it calls. Nothing
//! is created; the split is recorded on the run for the turn's end.

use super::{After, Entry, Proposed, SUB_TASKS_MAX};
use crate::engine::Engine;
use crate::model::{Issue, Repo, Run};
use crate::repo_choice::one_line_reason;
use crate::services::{IssueLinkService, IssueService, RepoService, RunService};
use crate::splits::{PLAN_MAX_BYTES, TITLE_MAX};
use anyhow::{bail, Result};

/// One `sub_tasks` entry as a turn gave it.
#[derive(Debug, Clone, Default)]
pub(crate) struct ProposedEntry {
    pub title: String,
    pub plan: String,
    pub repository: Option<String>,
    /// Positions in the list and keys of started sub-tasks, by commas.
    pub after: Option<String>,
}

/// What `propose_split` recorded.
pub(crate) struct Recorded {
    pub sub_tasks: usize,
    /// Said when these are the sub-tasks a person just rejected.
    pub warning: Option<String>,
}

/// What the entries are checked against.
pub(super) struct Context<'a> {
    /// The project's repositories.
    pub repos: &'a [Repo],
    /// The parent's sub-tasks a split keeps.
    pub kept: &'a [Issue],
    /// Whether the task has sub-tasks already.
    pub has_sub_tasks: bool,
}

/// The entries as recorded, or the first reason they cannot be.
pub(super) fn checked_entries(context: &Context, given: &[ProposedEntry]) -> Result<Vec<Entry>> {
    let least = if context.has_sub_tasks { 1 } else { 2 };
    if given.len() < least {
        bail!("propose at least {least} sub-tasks; a single one is the task itself");
    }
    let room = SUB_TASKS_MAX.saturating_sub(context.kept.len());
    if given.len() > room {
        bail!(
            "a task has at most {SUB_TASKS_MAX} sub-tasks and {} of them are kept, so propose at most {room}",
            context.kept.len()
        );
    }
    given
        .iter()
        .enumerate()
        .map(|(index, entry)| checked_entry(context, index + 1, entry))
        .collect()
}

fn checked_entry(context: &Context, position: usize, given: &ProposedEntry) -> Result<Entry> {
    let title = given.title.trim();
    if title.is_empty() || title.chars().count() > TITLE_MAX {
        bail!("sub-task {position} needs a title of 1 to {TITLE_MAX} characters");
    }
    let plan = given.plan.trim();
    if plan.is_empty() {
        bail!("sub-task {position} needs its part of the plan");
    }
    if given.plan.len() > PLAN_MAX_BYTES {
        bail!("the plan of sub-task {position} is over {PLAN_MAX_BYTES} bytes; shorten it");
    }
    Ok(Entry {
        title: title.to_string(),
        plan: given.plan.clone(),
        repo_id: repository(context.repos, position, given.repository.as_deref())?,
        after: after(context.kept, position, given.after.as_deref().unwrap_or(""))?,
        task_id: None,
    })
}

fn repository(repos: &[Repo], position: usize, named: Option<&str>) -> Result<Option<uuid::Uuid>> {
    let named = named.map(str::trim).filter(|name| !name.is_empty());
    let names = || {
        repos
            .iter()
            .map(|repo| repo.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    match (named, repos) {
        (None, []) => Ok(None),
        (Some(_), []) => bail!("this task's project has no repository; leave out the repository of sub-task {position}"),
        (None, [only]) => Ok(Some(only.id)),
        (None, _) => bail!(
            "sub-task {position} needs its repository; this project has: {}",
            names()
        ),
        (Some(name), _) => match repos.iter().find(|repo| repo.name.eq_ignore_ascii_case(name)) {
            Some(repo) => Ok(Some(repo.id)),
            None => bail!(
                "no repository named \"{name}\" in this project (sub-task {position}). Choose one of: {}",
                names()
            ),
        },
    }
}

/// `after` names earlier positions or started sub-tasks, so no circle is
/// possible and the links never contradict the order.
fn after(kept: &[Issue], position: usize, text: &str) -> Result<Vec<After>> {
    let mut found = Vec::new();
    for token in text
        .split(',')
        .map(str::trim)
        .filter(|token| !token.is_empty())
    {
        let link = match token.parse::<usize>() {
            Ok(earlier) if (1..position).contains(&earlier) => After::Position { position: earlier },
            Ok(other) => bail!(
                "sub-task {position} can start only after an earlier one in the list, not after {other}"
            ),
            Err(_) => match kept.iter().find(|sub| sub.issue_key.eq_ignore_ascii_case(token)) {
                Some(sub) => After::Task { task: sub.id },
                None => bail!(
                    "`{token}` in the `after` of sub-task {position} is neither an earlier position in the list nor a started sub-task of this task"
                ),
            },
        };
        if !found.contains(&link) {
            found.push(link);
        }
    }
    Ok(found)
}

impl Engine {
    /// `propose_split`: checks the split and records it on `run`, replacing
    /// one recorded before.
    pub(crate) async fn record_split(
        &self,
        run: &Run,
        issue: &Issue,
        reason: &str,
        entries: &[ProposedEntry],
    ) -> Result<Recorded> {
        let Some(reason) = one_line_reason(reason) else {
            bail!("give a one-line reason");
        };
        self.check_splittable(issue).await?;
        let Some(project) = issue.project_id else {
            bail!(
                "{} has no project; a task without one cannot have sub-tasks",
                issue.issue_key
            );
        };
        let repos = RepoService::new(&self.db).of_project(project).await?;
        let standing = self.standing_of(issue.id).await?;
        let context = Context {
            repos: &repos,
            kept: &standing.kept,
            has_sub_tasks: self.is_parent(issue.id).await?,
        };
        let proposed = Proposed {
            from: "propose_split".into(),
            reason,
            entries: checked_entries(&context, entries)?,
        };
        RunService::new(&self.db)
            .record_split(run.id, &serde_json::to_string(&proposed)?)
            .await?;
        Ok(Recorded {
            sub_tasks: proposed.entries.len(),
            warning: self.repeat_warning(issue.id, &proposed.entries).await?,
        })
    }

    /// Refuses a task that cannot be split now: a sub-task, and one whose work
    /// has started, since only the planning turn splits.
    pub(crate) async fn check_splittable(&self, issue: &Issue) -> Result<()> {
        if let Some(parent) = IssueLinkService::new(&self.db).parent_of(issue.id).await? {
            let parent = IssueService::new(&self.db).get(parent).await?;
            bail!(
                "{} is a sub-task of {}; a sub-task cannot be split",
                issue.issue_key,
                parent.issue_key
            );
        }
        if issue.pr_number.is_some() {
            bail!(
                "{} has a pull request: its work has started, so this is not the turn that plans it",
                issue.issue_key
            );
        }
        let (_, wrote) = RunService::new(&self.db).live_and_wrote(issue.id).await?;
        if wrote > 0 {
            bail!(
                "a run of {} already wrote to a checkout: its work has started, so this is not the turn that plans it",
                issue.issue_key
            );
        }
        Ok(())
    }
}

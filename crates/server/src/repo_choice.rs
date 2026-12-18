//! A task filed in a project with several repositories starts without one;
//! its turn chooses through `choose_repository`, and the choice is applied
//! when that turn hands the task on. A choice that lists other repositories
//! is a proposed split instead (see `split_proposals.rs`).
//!
//! The repository is *open* when the task has none and its project has two or
//! more. That one predicate decides the tool, the prompt and the completion
//! gate, so it needs no notion of a planning step.

use crate::db;
use crate::engine::{Engine, CLEANUP_MOVED};
use crate::model::{Issue, Repo, Run};
use crate::services::issues::NewRepoChoice;
use crate::services::{IssueLinkService, IssueService, RepoService, RunService};
use crate::split_proposals::Proposed;
use crate::splits::{recorded_split, OtherEntry};
use anyhow::{bail, Result};
use hulahoop_core::{IssueEvent, IssueStatus};
use sea_orm::TransactionTrait;
use uuid::Uuid;

/// How long a stored reason may be, in characters.
const REASON_MAX: usize = 300;

/// The repository an agent chose for a task, as a person reads it.
#[derive(Debug, Clone, PartialEq, async_graphql::SimpleObject)]
pub struct RepoChoice {
    /// The agent's name; `an agent` when it is gone.
    pub agent: String,
    pub reason: String,
    pub created_at: String,
}

/// What an empty repository's line says it is.
const EMPTY: &str = "it has no files yet";

/// One line per repository: `` - `name` (`owner/name`): description ``, the
/// GitHub name only for a repository on GitHub, and a word on an empty one.
pub(crate) fn repository_lines(repos: &[Repo]) -> String {
    repos
        .iter()
        .map(|repo| {
            let full = repo
                .full_name()
                .map(|full| format!(" (`{full}`)"))
                .unwrap_or_default();
            format!("- `{}`{full}: {}", repo.name, line_text(repo))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The text after a repository's name: its description, and whether it is
/// empty.
fn line_text(repo: &Repo) -> String {
    let description = repo
        .description
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty());
    match (description, repo.base_empty) {
        (Some(text), false) => text.to_string(),
        (None, false) => "no description yet".to_string(),
        (Some(text), true) => format!("{text} Empty: {EMPTY}."),
        (None, true) => format!("empty: {EMPTY}"),
    }
}

/// The reason as stored: its first line, trimmed, at most [`REASON_MAX`]
/// characters. `None` when nothing is left.
pub(crate) fn one_line_reason(reason: &str) -> Option<String> {
    let line = reason.trim().lines().next().unwrap_or_default().trim();
    (!line.is_empty()).then(|| line.chars().take(REASON_MAX).collect())
}

impl Engine {
    /// The repositories a turn of `issue` chooses from: empty unless the task
    /// has no repository, is no parent, and its project has two or more,
    /// oldest first.
    pub(crate) async fn open_repository_choice(&self, issue: &Issue) -> Result<Vec<Repo>> {
        let (None, Some(project)) = (issue.repo_id, issue.project_id) else {
            return Ok(vec![]);
        };
        if self.is_parent(issue.id).await? {
            return Ok(vec![]);
        }
        let repos = RepoService::new(&self.db).of_project(project).await?;
        Ok(if repos.len() >= 2 { repos } else { vec![] })
    }

    /// `choose_repository`: records the repository `run` named, and the other
    /// repositories it listed, to be applied when the turn hands the task on.
    /// A later call replaces an earlier one; a refused call records nothing.
    pub(crate) async fn record_repository_choice(
        &self,
        run: &Run,
        issue: &Issue,
        name: &str,
        reason: &str,
        others: &[OtherEntry],
    ) -> Result<Repo> {
        let repos = self.open_repository_choice(issue).await?;
        if repos.is_empty() {
            bail!("this task's repository is not open to choose");
        }
        let Some(reason) = one_line_reason(reason) else {
            bail!("give a one-line reason");
        };
        let wanted = name.trim();
        let matching: Vec<&Repo> = repos
            .iter()
            .filter(|repo| repo.answers_to(wanted))
            .collect();
        let repo = match matching.as_slice() {
            [repo] => (*repo).clone(),
            [] => {
                let names: Vec<&str> = repos.iter().map(|repo| repo.name.as_str()).collect();
                bail!(
                    "no repository named \"{wanted}\" in this project. Choose one of: {}",
                    names.join(", ")
                )
            }
            _ => bail!(
                "more than one repository is named \"{wanted}\"; ask a person with ask_question"
            ),
        };
        let split = recorded_split(issue, &repos, &repo, &reason, others)?;
        if split.is_some() {
            self.check_choice_may_split(issue).await?;
        }
        let split = match split {
            Some(split) => Some(split),
            None => self.split_from_propose_split(run).await?,
        };
        RunService::new(&self.db)
            .record_repo_choice(run.id, repo.id, &reason, split)
            .await?;
        Ok(repo)
    }

    /// Refuses `others` on a task already in a split. A sub-task's pieces are
    /// filed after it, which a repository listed to merge before cannot be,
    /// so `propose_split` splits it.
    async fn check_choice_may_split(&self, issue: &Issue) -> Result<()> {
        if let Some(parent) = IssueLinkService::new(&self.db).parent_of(issue.id).await? {
            let parent = IssueService::new(&self.db).get(parent).await?;
            bail!(
                "{} is a sub-task of {}; to split it across repositories call propose_split and name each piece's repository",
                issue.issue_key,
                parent.issue_key
            );
        }
        if self.in_split(issue.id).await? {
            bail!("this task is already part of a split and cannot be split again; choose without others");
        }
        Ok(())
    }

    /// The split `run` recorded through `propose_split`, which a choice
    /// without `others` leaves in place; one `choose_repository` recorded is
    /// cleared with the choice it came with.
    async fn split_from_propose_split(&self, run: &Run) -> Result<Option<String>> {
        let recorded = RunService::new(&self.db)
            .turn_result(run.id)
            .await?
            .and_then(|result| result.split);
        Ok(recorded.filter(|raw| {
            serde_json::from_str::<Proposed>(raw).is_ok_and(|split| split.from == "propose_split")
        }))
    }

    /// Called before a turn hands the task on. Applies the repository the turn
    /// chose while the choice is open; without one the task is blocked with
    /// the repositories listed for a person. `true` when the handover may go on.
    pub(crate) async fn settle_repository(&self, issue: &Issue, run: &Run) -> Result<bool> {
        let repos = self.open_repository_choice(issue).await?;
        if repos.is_empty() {
            return Ok(true);
        }
        let choice = RunService::new(&self.db)
            .turn_result(run.id)
            .await?
            .and_then(|result| {
                let repo = result
                    .repo_id
                    .filter(|id| repos.iter().any(|known| known.id == *id))?;
                Some((repo, result.repo_reason.unwrap_or_default()))
            });
        let Some((repo_id, reason)) = choice else {
            let agent = self
                .author_name("agent", Some(&run.agent_id.to_string()))
                .await?;
            let note = format!(
                "{agent} finished its turn without choosing a repository, so the task has nowhere to land. This project has:\n{}\nAnswer with the repository this task belongs in; the task is planned again with your answer.",
                repository_lines(&repos)
            );
            self.comment(
                issue.id,
                hulahoop_core::AuthorType::Server,
                None,
                &note,
                true,
            )
            .await?;
            self.transition(issue.id, IssueEvent::Blocked).await?;
            return Ok(false);
        };
        let now = db::now_rfc3339();
        let tx = self.db.orm.begin().await?;
        IssueService::set_repo_in(&tx, issue.id, Some(repo_id), &now).await?;
        IssueService::set_repo_choice_in(
            &tx,
            NewRepoChoice {
                issue_id: issue.id,
                repo_id,
                run_id: run.id,
                agent_id: run.agent_id,
                reason: &reason,
                status: &issue.status,
                at: &now,
            },
        )
        .await?;
        tx.commit().await?;
        // A sibling that waited only because this task might choose its
        // repository is free once it chose another.
        let released = IssueLinkService::new(&self.db)
            .released_by(issue.id)
            .await?;
        self.start_if_free(&released).await;
        Ok(true)
    }

    /// A task moved back into the status its repository was chosen in, before
    /// any turn wrote to a checkout, gets the choice back: the old checkout is
    /// cleaned up and the status's turn chooses again. Returns whether it acted.
    pub(crate) async fn reopen_repository_choice(
        &self,
        issue: &Issue,
        target: IssueStatus,
    ) -> Result<bool> {
        let row = IssueService::new(&self.db)
            .repo_choice_made_in(issue.id, target.as_str())
            .await?;
        let Some((repo_id, agent_id)) = row.filter(|(repo, _)| issue.repo_id == Some(*repo)) else {
            return Ok(false);
        };
        let (live, written) = RunService::new(&self.db).live_and_wrote(issue.id).await?;
        if live > 0 || written > 0 {
            return Ok(false);
        }
        if let Err(error) = self.queue_cleanup(issue, CLEANUP_MOVED).await {
            tracing::warn!(issue = %issue.id, %error, "could not queue the cleanup of the given-back checkout");
        }
        let repo = RepoService::new(&self.db).get(repo_id).await?.name;
        let tx = self.db.orm.begin().await?;
        IssueService::set_repo_in(&tx, issue.id, None, &db::now_rfc3339()).await?;
        IssueService::forget_repo_choice_in(&tx, issue.id).await?;
        tx.commit().await?;
        let agent = self
            .author_name("agent", Some(&agent_id.to_string()))
            .await?;
        self.comment(
            issue.id,
            hulahoop_core::AuthorType::Server,
            None,
            &format!("The choice of `{repo}` by {agent} was given back: nothing had been written there, so this turn chooses again."),
            false,
        )
        .await?;
        Ok(true)
    }

    /// The repository an agent chose for the task, while that choice stands.
    pub async fn repository_choice(&self, issue_id: Uuid) -> Result<Option<RepoChoice>> {
        let row = IssueService::new(&self.db).repo_choice(issue_id).await?;
        Ok(row.map(|(agent, reason, created_at)| RepoChoice {
            agent: agent.unwrap_or_else(|| "an agent".into()),
            reason,
            created_at,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::{one_line_reason, repository_lines};
    use crate::model::Repo;
    use chrono::Utc;
    use uuid::Uuid;

    fn repo(name: &str, description: Option<&str>) -> Repo {
        Repo {
            id: Uuid::now_v7(),
            project_id: Uuid::now_v7(),
            name: name.into(),
            remote_url: None,
            vcs: "jj".into(),
            base_revision: None,
            base_bookmark: "main".into(),
            contract: String::new(),
            contract_version: "1".into(),
            fetched_at: None,
            created_at: Utc::now(),
            description: description.map(Into::into),
            environment: None,
            setup_command: String::new(),
            format_command: String::new(),
            command_files: String::new(),
            commands_recorded_at: None,
            cache_variables: String::new(),
            onboarded_at: None,
            base_empty: false,
        }
    }

    #[test]
    fn each_repository_is_a_line_and_a_blank_description_says_so() {
        let lines = repository_lines(&[repo("api", Some("The API.")), repo("web", Some("  "))]);
        assert_eq!(lines, "- `api`: The API.\n- `web`: no description yet");
    }

    #[test]
    fn a_reason_keeps_its_first_line_and_an_empty_one_is_none() {
        assert_eq!(
            one_line_reason("  It is there.\nMore.").as_deref(),
            Some("It is there.")
        );
        assert_eq!(one_line_reason(" \n "), None);
        assert_eq!(one_line_reason(&"x".repeat(400)).unwrap().len(), 300);
    }
}

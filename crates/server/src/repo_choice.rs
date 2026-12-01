//! A task filed in a project with several repositories starts without one;
//! its turn chooses through `choose_repository`, and the choice is applied
//! when that turn hands the task on.
//!
//! The repository is *open* when the task has none and its project has two or
//! more. That one predicate decides the tool, the prompt and the completion
//! gate, so it needs no notion of a planning step.

use crate::engine::{Engine, CLEANUP_MOVED};
use crate::model::{Issue, Repo, Run};
use crate::splits::{recorded_split, OtherEntry};
use anyhow::{bail, Result};
use hulahoop_core::{IssueEvent, IssueStatus};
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

/// The project's repository when it has exactly one; a task filed there takes
/// it at once. With none or several the task starts without one.
pub(crate) async fn sole_repo_of(
    pool: &sqlx::SqlitePool,
    project_id: Uuid,
) -> sqlx::Result<Option<Uuid>> {
    let repos: Vec<Uuid> = sqlx::query_scalar("select id from repos where project_id = ? limit 2")
        .bind(project_id)
        .fetch_all(pool)
        .await?;
    Ok(match repos.as_slice() {
        [only] => Some(*only),
        _ => None,
    })
}

/// One line per repository: `` - `name`: description ``.
pub(crate) fn repository_lines(repos: &[Repo]) -> String {
    repos
        .iter()
        .map(|repo| {
            let description = repo
                .description
                .as_deref()
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .unwrap_or("no description yet");
            format!("- `{}`: {description}", repo.name)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The reason as stored: its first line, trimmed, at most [`REASON_MAX`]
/// characters. `None` when nothing is left.
fn one_line_reason(reason: &str) -> Option<String> {
    let line = reason.trim().lines().next().unwrap_or_default().trim();
    (!line.is_empty()).then(|| line.chars().take(REASON_MAX).collect())
}

impl Engine {
    /// The repositories a turn of `issue` chooses from: empty unless the task
    /// has no repository and its project has two or more, oldest first.
    pub(crate) async fn open_repository_choice(&self, issue: &Issue) -> Result<Vec<Repo>> {
        let (None, Some(project)) = (issue.repo_id, issue.project_id) else {
            return Ok(vec![]);
        };
        let repos: Vec<Repo> =
            sqlx::query_as("select * from repos where project_id = ? order by created_at, id")
                .bind(project)
                .fetch_all(&self.db.pool)
                .await?;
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
            .filter(|repo| repo.name.eq_ignore_ascii_case(wanted))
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
        let split = recorded_split(issue, &repos, &repo, others)?;
        if split.is_some() && self.in_split(issue.id).await? {
            bail!("this task is already part of a split and cannot be split again; choose without others");
        }
        sqlx::query(
            "insert into run_turn_results (run_id, repo_id, repo_reason, split, updated_at) values (?, ?, ?, ?, ?)
             on conflict(run_id) do update set repo_id = excluded.repo_id,
               repo_reason = excluded.repo_reason, split = excluded.split,
               updated_at = excluded.updated_at",
        )
        .bind(run.id)
        .bind(repo.id)
        .bind(&reason)
        .bind(split)
        .bind(crate::db::now_rfc3339())
        .execute(&self.db.pool)
        .await?;
        Ok(repo)
    }

    /// Called before a turn hands the task on. Applies the repository the turn
    /// chose while the choice is open; without one the task is blocked with
    /// the repositories listed for a person. `true` when the handover may go on.
    pub(crate) async fn settle_repository(&self, issue: &Issue, run: &Run) -> Result<bool> {
        let repos = self.open_repository_choice(issue).await?;
        if repos.is_empty() {
            // Chosen already, perhaps by this very run in a completion that
            // was interrupted: finish its split.
            self.apply_split(issue.id, run).await?;
            return Ok(true);
        }
        let choice = self.turn_result(run.id).await?.and_then(|result| {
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
        let now = crate::db::now_rfc3339();
        let mut tx = self.db.pool.begin().await?;
        sqlx::query("update issues set repo_id = ?, updated_at = ? where id = ?")
            .bind(repo_id)
            .bind(&now)
            .bind(issue.id)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "insert or replace into issue_repo_choices (issue_id, repo_id, run_id, agent_id, reason, status, created_at)
             values (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(issue.id)
        .bind(repo_id)
        .bind(run.id)
        .bind(run.agent_id)
        .bind(&reason)
        .bind(&issue.status)
        .bind(&now)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.apply_split(issue.id, run).await?;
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
        let row: Option<(Uuid, Uuid)> = sqlx::query_as(
            "select repo_id, agent_id from issue_repo_choices where issue_id = ? and status = ?",
        )
        .bind(issue.id)
        .bind(target.as_str())
        .fetch_optional(&self.db.pool)
        .await?;
        let Some((repo_id, agent_id)) = row.filter(|(repo, _)| issue.repo_id == Some(*repo)) else {
            return Ok(false);
        };
        let (live, written): (i64, i64) = sqlx::query_as(
            "select coalesce(sum(status in ('queued', 'running')), 0),
                    coalesce(sum(repo_id is not null and (head_bookmark is not null or changed_paths <> '[]')), 0)
               from runs where issue_id = ?",
        )
        .bind(issue.id)
        .fetch_one(&self.db.pool)
        .await?;
        if live > 0 || written > 0 {
            return Ok(false);
        }
        if let Err(error) = self.queue_cleanup(issue, CLEANUP_MOVED).await {
            tracing::warn!(issue = %issue.id, %error, "could not queue the cleanup of the given-back checkout");
        }
        let repo: String = sqlx::query_scalar("select name from repos where id = ?")
            .bind(repo_id)
            .fetch_one(&self.db.pool)
            .await?;
        let mut tx = self.db.pool.begin().await?;
        sqlx::query("update issues set repo_id = null, updated_at = ? where id = ?")
            .bind(crate::db::now_rfc3339())
            .bind(issue.id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("delete from issue_repo_choices where issue_id = ?")
            .bind(issue.id)
            .execute(&mut *tx)
            .await?;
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
        let row: Option<(Option<String>, String, String)> = sqlx::query_as(
            "select a.name, c.reason, c.created_at from issue_repo_choices c
               left join agents a on a.id = c.agent_id where c.issue_id = ?",
        )
        .bind(issue_id)
        .fetch_optional(&self.db.pool)
        .await?;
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

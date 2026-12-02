//! Projects, milestones and artifacts: the tenancy the loop hangs off.
//!
//! A project carries the prefix an issue is named by; a milestone is a body of work
//! an issue can point at; an artifact is a file, optionally filed under a milestone.
//! They live in their own impl block because none of them touch the state machine.

use crate::engine::Engine;
use crate::model::*;
use crate::services::{
    MilestoneService, ProjectService, RepoService, RunnerJobService, WorkspaceService,
};
use anyhow::{anyhow, bail, Result};
use uuid::Uuid;

/// The colours a project can wear, in the order a new project picks them.
pub const PROJECT_COLORS: [&str; 8] = [
    "#2f7ad8", "#1f9d7a", "#c2692b", "#6a5acd", "#d4558a", "#b88100", "#d03b3b", "#64748b",
];

impl Engine {
    // ---- github -------------------------------------------------------------

    /// The repositories this app's installation can reach. Read over the app JWT,
    /// because an installation token is already narrowed to one repository.
    pub async fn github_repositories(&self) -> Result<Vec<crate::github::GithubRepo>> {
        let app = self
            .stored_app(crate::github::PROVIDER, crate::connectors::KIND_GITHUB_APP)
            .await?
            .ok_or_else(|| {
                // Two very different situations reach this line, and the user's fix
                // differs: paste a key, or replace a key whose vault will not open.
                anyhow!(
                    "no usable GitHub app is stored. Paste the app id and its private key in Settings (replacing any stored value), install the app on the repositories you want, then try again."
                )
            })?;
        let jwt = crate::github::mint_token(&app.app_id, &app.private_key)?;
        crate::github::list_repositories(&crate::github::http_client(), &jwt).await
    }

    /// Where the app is installed, and what each installation grants against
    /// what Hulahoop needs. Empty when no app is stored or its key cannot sign.
    pub async fn github_installations(&self) -> Result<Vec<crate::github::GithubInstallation>> {
        let Some(jwt) = self.github_token().await? else {
            return Ok(Vec::new());
        };
        crate::github::installations_at(&crate::github::http_client(), &self.github_api, &jwt).await
    }

    // ---- workspaces ----------------------------------------------------------

    /// A workspace is the top of the tree: projects live in it, and an issue that
    /// belongs to no project is still filed here, keyed by the workspace prefix.
    pub async fn create_workspace(&self, name: &str, prefix: Option<&str>) -> Result<Workspace> {
        let name = name.trim().to_string();
        if name.len() < 2 {
            bail!("a workspace needs a name");
        }
        let prefix = match prefix.map(str::trim).filter(|raw| !raw.is_empty()) {
            Some(raw) => Self::normalise_prefix(raw)?,
            None => Self::derive_prefix(&name),
        };
        let workspace = WorkspaceService::new(&self.db)
            .create(&name, &prefix)
            .await?;
        let id = workspace.id;
        if let Ok(user) = self.db.local_user_id().await {
            sqlx::query("insert or ignore into workspace_members (workspace_id, user_id, role) values (?, ?, 'owner')")
                .bind(id)
                .bind(user)
                .execute(&self.db.pool)
                .await?;
        }
        Ok(workspace)
    }

    pub async fn update_workspace(
        &self,
        id: Uuid,
        name: Option<String>,
        default_prefix: Option<String>,
    ) -> Result<Workspace> {
        let workspaces = WorkspaceService::new(&self.db);
        let workspace = workspaces.get(id).await?;
        let name = match name
            .map(|value| value.trim().to_string())
            .filter(|v| !v.is_empty())
        {
            Some(value) if value.len() >= 2 => value,
            Some(_) => bail!("a workspace needs a name"),
            None => workspace.name.clone(),
        };
        let prefix = match default_prefix
            .map(|value| value.trim().to_string())
            .filter(|v| !v.is_empty())
        {
            Some(raw) => Self::normalise_prefix(&raw)?,
            None => workspace.default_prefix.clone(),
        };
        // A project in this workspace must not already use the new workspace prefix,
        // or two different sets of issues would share one key space.
        let clash = ProjectService::new(&self.db)
            .find_by_prefix(id, &prefix)
            .await?
            .map(|project| project.name);
        if let Some(project) = clash {
            bail!("the project {project} already uses {prefix}; pick another workspace prefix");
        }
        workspaces.rename(id, &name, &prefix).await?;
        if prefix != workspace.default_prefix {
            sqlx::query(
                "update issues set issue_key = ? || '-' || number where workspace_id = ? and project_id is null",
            )
            .bind(&prefix)
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        }
        workspaces.get(id).await
    }

    /// `(user id, name, email, role)` — a workspace is shared or it is not, but the
    /// list of people is what makes that visible.
    pub async fn workspace_members(&self, workspace_id: Uuid) -> Result<Vec<WorkspaceMember>> {
        Ok(sqlx::query_as::<_, WorkspaceMember>(
            "select m.user_id, u.name, u.email, m.role from workspace_members m join users u on u.id = m.user_id where m.workspace_id = ? order by u.name",
        )
        .bind(workspace_id)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// Unlink a repository from its project. Open tasks still work in it, and
    /// a repository with runs carries their history (deleting it would cascade
    /// to those runs), so either blocks the unlink. Finished tasks without
    /// runs just lose the link.
    pub async fn unlink_repo(&self, repo_id: Uuid) -> Result<Project> {
        let project_id = RepoService::new(&self.db).get(repo_id).await?.project_id;
        let open: i64 = sqlx::query_scalar(
            "select count(*) from issues where repo_id = ? and status not in ('done', 'cancelled')",
        )
        .bind(repo_id)
        .fetch_one(&self.db.pool)
        .await?;
        if open > 0 {
            let (noun, verb) = if open == 1 {
                ("task", "uses")
            } else {
                ("tasks", "use")
            };
            bail!("{open} open {noun} still {verb} this repository. Finish or move them first.");
        }
        let runs: i64 = sqlx::query_scalar("select count(*) from runs where repo_id = ?")
            .bind(repo_id)
            .fetch_one(&self.db.pool)
            .await?;
        if runs > 0 {
            bail!("This repository has run history, which unlinking would delete.");
        }
        let mut tx = self.db.pool.begin().await?;
        sqlx::query("update issues set repo_id = null where repo_id = ?")
            .bind(repo_id)
            .execute(&mut *tx)
            .await?;
        RepoService::delete_in(&mut tx, repo_id).await?;
        tx.commit().await?;
        // A project left with one repository keeps no reference copy: a fetch
        // of the last one tells the runner to drop it.
        let left = RepoService::new(&self.db).of_project(project_id).await?;
        if let [last] = left.as_slice() {
            RunnerJobService::new(&self.db)
                .queue(last.id, None, "fetch", serde_json::json!({}))
                .await?;
        }
        ProjectService::new(&self.db).get(project_id).await
    }

    // ---- projects, milestones, artifacts -------------------------------------

    /// `BAL`, not `bal` and not `BAL-15`. Two to five characters, letters and
    /// digits, so a key always reads the same way in a log and a branch name.
    pub fn normalise_prefix(raw: &str) -> Result<String> {
        let cleaned: String = raw
            .trim()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_uppercase();
        if cleaned.len() < 2 || cleaned.len() > 5 {
            bail!("a prefix is two to five letters or digits, like BAL or ATL");
        }
        Ok(cleaned)
    }

    /// The prefix a name suggests: `Local` becomes `LOC`, `Bali` becomes `BAL`.
    /// Used when nobody typed one, so a workspace or project is never keyless.
    pub fn derive_prefix(name: &str) -> String {
        let letters: String = name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_uppercase();
        match letters.len() {
            0 => "WS".into(),
            1..=3 => letters,
            _ => letters[..3].to_string(),
        }
    }

    pub async fn set_project_prefix(&self, project_id: Uuid, prefix: &str) -> Result<Project> {
        let prefix = Self::normalise_prefix(prefix)?;
        let projects = ProjectService::new(&self.db);
        let project = projects.get(project_id).await?;
        let taken = projects
            .find_by_prefix(project.workspace_id, &prefix)
            .await?
            .filter(|other| other.id != project_id);
        if taken.is_some() {
            bail!("the prefix {prefix} is already used by another project in this workspace");
        }
        // Workspace-level issues carry the workspace prefix, so a project claiming
        // it would mint keys that collide with theirs.
        let workspace = WorkspaceService::new(&self.db)
            .get(project.workspace_id)
            .await?;
        if workspace.default_prefix == prefix {
            bail!(
                "{prefix} is the workspace prefix, used by issues filed with no project. Pick another one."
            );
        }
        projects.set_prefix(project_id, &prefix).await?;
        // Keys are stored, so renaming a prefix is a decision about the past too:
        // rewrite this project's keys and leave every other project's alone.
        sqlx::query("update issues set issue_key = ? || '-' || number where project_id = ?")
            .bind(&prefix)
            .bind(project_id)
            .execute(&self.db.pool)
            .await?;
        projects.get(project_id).await
    }

    /// The next number and the key that carries it, scoped to the project — or to
    /// the workspace's own bucket when the issue belongs to no project.
    pub async fn next_issue_key(
        &self,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
    ) -> Result<(i64, String)> {
        let prefix = match project_id {
            Some(id) => {
                let project = ProjectService::new(&self.db).get(id).await?;
                match project.prefix {
                    Some(prefix) => prefix,
                    None => Self::derive_prefix(&project.name),
                }
            }
            None => {
                let workspace = WorkspaceService::new(&self.db).get(workspace_id).await?;
                workspace.default_prefix
            }
        };
        let highest: Option<(i64,)> =
            match project_id {
                Some(id) => {
                    sqlx::query_as("select max(number) from issues where project_id = ?")
                        .bind(id)
                        .fetch_optional(&self.db.pool)
                        .await?
                }
                None => sqlx::query_as(
                    "select max(number) from issues where workspace_id = ? and project_id is null",
                )
                .bind(workspace_id)
                .fetch_optional(&self.db.pool)
                .await?,
            };
        // A task moved to another project keeps its key, so the next number
        // here may already be taken; skip past it.
        let mut number = highest.map(|(n,)| n).unwrap_or(0) + 1;
        loop {
            let key = format!("{prefix}-{number}");
            let taken: bool =
                sqlx::query_scalar("select exists(select 1 from issues where issue_key = ?)")
                    .bind(&key)
                    .fetch_one(&self.db.pool)
                    .await?;
            if !taken {
                return Ok((number, key));
            }
            number += 1;
        }
    }

    pub async fn set_issue_milestone(
        &self,
        issue_id: Uuid,
        milestone_id: Option<Uuid>,
    ) -> Result<Issue> {
        if let Some(id) = milestone_id {
            let milestone = MilestoneService::new(&self.db).get(id).await?;
            let issue = self.issue(issue_id).await?;
            if milestone.workspace_id != issue.workspace_id {
                bail!("that milestone belongs to another workspace");
            }
        }
        sqlx::query("update issues set milestone_id = ?, updated_at = ? where id = ?")
            .bind(milestone_id)
            .bind(crate::db::now_rfc3339())
            .bind(issue_id)
            .execute(&self.db.pool)
            .await?;
        self.issue(issue_id).await
    }
}

impl Engine {
    /// Closes a task that has no repository. There is no code to merge and no
    /// base to move, so the merge is only the transition; `merged_at` still
    /// dates the finish so cost reporting attributes the task's effort.
    async fn close_without_repository(
        &self,
        issue: &crate::model::Issue,
    ) -> anyhow::Result<crate::model::Issue> {
        sqlx::query("update issues set merged_at = ?, updated_at = ? where id = ?")
            .bind(crate::db::now_rfc3339())
            .bind(crate::db::now_rfc3339())
            .bind(issue.id)
            .execute(&self.db.pool)
            .await?;
        self.comment(
            issue.id,
            hulahoop_core::AuthorType::Server,
            None,
            "Closed. This task has no repository, so there is nothing to merge.",
            false,
        )
        .await?;
        self.transition(issue.id, hulahoop_core::IssueEvent::Merge)
            .await
    }

    /// Closes a task whose project has no pull request to read a merge from.
    ///
    /// A repository with no GitHub remote still has a loop in it: the head the
    /// review looked at is what the work became, so it becomes the base and the
    /// merge is recorded against the run's own revision.
    async fn merge_without_pull_request(
        &self,
        issue: &crate::model::Issue,
    ) -> anyhow::Result<crate::model::Issue> {
        let head: Option<(Option<String>,)> = sqlx::query_as(
            "select head_revision from runs where issue_id = ? and head_revision is not null \
             order by created_at desc limit 1",
        )
        .bind(issue.id)
        .fetch_optional(&self.db.pool)
        .await?;
        let revision = head.and_then(|(revision,)| revision).ok_or_else(|| {
            anyhow::anyhow!("nothing was published on this task, so there is nothing to merge yet")
        })?;

        sqlx::query(
            "update issues set merge_revision = ?, merged_at = ?, updated_at = ? where id = ?",
        )
        .bind(&revision)
        .bind(crate::db::now_rfc3339())
        .bind(crate::db::now_rfc3339())
        .bind(issue.id)
        .execute(&self.db.pool)
        .await?;
        // The base only becomes the merged head once the remote has it: a
        // runner moves the base bookmark forward in the mirror and pushes it,
        // and that landing records the new base. Recording it here first would
        // let the next fetch, which still sees the old remote, contradict it.
        if let Some(repo_id) = issue.repo_id {
            RunnerJobService::new(&self.db)
                .queue(
                    repo_id,
                    Some(issue.id),
                    "land",
                    serde_json::json!({ "revision": revision }),
                )
                .await?;
        }
        self.comment(
            issue.id,
            hulahoop_core::AuthorType::Server,
            None,
            &format!(
                "Merged as {}. There is no pull request on this project, so the head the review looked at is pushed to the base branch.",
                &revision[..12.min(revision.len())]
            ),
            false,
        )
        .await?;
        self.transition(issue.id, hulahoop_core::IssueEvent::Merge)
            .await
    }

    /// Records a merge as GitHub describes it.
    ///
    /// The revision a merge produced only exists on GitHub's side, so it is read
    /// from the pull request instead of typed by a person: a hand-pasted hash is
    /// the kind of fact that is right once and stale afterwards.
    pub async fn merge_issue(&self, issue_id: uuid::Uuid) -> anyhow::Result<crate::model::Issue> {
        let issue = self.issue(issue_id).await?;
        let Some(repo_id) = issue.repo_id else {
            return self.close_without_repository(&issue).await;
        };
        let Some(number) = issue.pr_number else {
            // No pull request: either the project has no GitHub remote at all, or
            // the handover never opened one. Both mean there is no GitHub side to
            // read, and the run's own head is the merge.
            return self.merge_without_pull_request(&issue).await;
        };
        let repo = RepoService::new(&self.db).get(repo_id).await?;
        let remote = crate::api::clone_url(&repo).ok_or_else(|| {
            anyhow::anyhow!(
                "repository {} has no remote to talk to github through",
                repo.name
            )
        })?;
        let (owner, name) = crate::github::split_remote(&remote)
            .ok_or_else(|| anyhow::anyhow!("{remote} is not a github repository"))?;

        let app = self
            .stored_app(crate::github::PROVIDER, crate::connectors::KIND_GITHUB_APP)
            .await?
            .ok_or_else(|| {
                anyhow::anyhow!("no usable GitHub app is stored, so the merge cannot be read back")
            })?;
        let jwt = crate::github::mint_token(&app.app_id, &app.private_key)?;
        let http = crate::github::http_client();
        let token = crate::github::installation_token(
            &http,
            &jwt,
            &owner,
            &name,
            &crate::github::TokenScope::repository(),
        )
        .await?;
        let state = crate::github::pull_request(&http, &token, &owner, &name, number).await?;

        if !state.merged {
            anyhow::bail!(
                "pull request #{number} is still {} on github. Merge it there first, then press again — the revision comes from github, so nothing has to be typed."
                , state.state
            );
        }
        let merge_revision = state.merge_commit_sha.ok_or_else(|| {
            anyhow::anyhow!("github reports #{number} merged but names no revision")
        })?;
        self.record_github_merge(issue_id, repo_id, &merge_revision, state.merged_at)
            .await
    }

    /// Records a merge GitHub made: the revision it produced becomes the task's
    /// merge and the repository's base, the task says so, closes, and the mirror
    /// fetches. Shared by the Merge button on a task, which reads a merge back
    /// from GitHub, and the one on a pull request, which made it.
    pub(crate) async fn record_github_merge(
        &self,
        issue_id: uuid::Uuid,
        repo_id: uuid::Uuid,
        merge_revision: &str,
        merged_at: Option<String>,
    ) -> anyhow::Result<crate::model::Issue> {
        sqlx::query(
            "update issues set merge_revision = ?, merged_at = ?, updated_at = ? where id = ?",
        )
        .bind(merge_revision)
        .bind(merged_at.unwrap_or_else(crate::db::now_rfc3339))
        .bind(crate::db::now_rfc3339())
        .bind(issue_id)
        .execute(&self.db.pool)
        .await?;
        RepoService::new(&self.db)
            .set_base_revision(repo_id, merge_revision)
            .await?;
        self.comment(
            issue_id,
            hulahoop_core::AuthorType::Server,
            None,
            &format!(
                "Merged as {} on github. The repository's base is now that revision, so the next task starts from the merge.",
                &merge_revision[..12.min(merge_revision.len())]
            ),
            false,
        )
        .await?;
        let merged = self
            .transition(issue_id, hulahoop_core::IssueEvent::Merge)
            .await?;
        self.fetch_after_merge(Some(repo_id)).await;
        Ok(merged)
    }

    /// A merge moves the base, so the mirror fetches: the next task's checkout
    /// starts from the newest revision instead of the one before the merge. The
    /// merge is already recorded, so a fetch that cannot be queued is logged
    /// rather than reported as a failed merge.
    async fn fetch_after_merge(&self, repo_id: Option<uuid::Uuid>) {
        let Some(repo_id) = repo_id else {
            return;
        };
        if let Err(error) = RunnerJobService::new(&self.db)
            .queue(repo_id, None, "fetch", serde_json::json!({}))
            .await
        {
            tracing::warn!(repo = %repo_id, %error, "could not queue the fetch after a merge");
        }
    }
}

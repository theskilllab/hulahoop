//! Projects, milestones and artifacts: the tenancy the loop hangs off.
//!
//! A project carries the prefix an issue is named by; a milestone is a body of work
//! an issue can point at; an artifact is a file, optionally filed under a milestone.
//! They live in their own impl block because none of them touch the state machine.

use crate::connectors::KIND_GITHUB_APP;
use crate::engine::Engine;
use crate::github;
use crate::github::{GithubInstallation, GithubRepo, PROVIDER};
use crate::model::Issue;
use crate::model::*;
use crate::services::{
    IssueService, MemberService, MemoryService, MilestoneService, ProjectService, RepoService,
    RunService, RunnerJobService, SkillService, WorkspaceService,
};
use anyhow::{anyhow, bail, Result};
use sea_orm::TransactionTrait;
use uuid::Uuid;

/// The colours a project can wear, in the order a new project picks them.
pub const PROJECT_COLORS: [&str; 8] = [
    "#2f7ad8", "#1f9d7a", "#c2692b", "#6a5acd", "#d4558a", "#b88100", "#d03b3b", "#64748b",
];

impl Engine {
    // ---- github -------------------------------------------------------------

    /// The repositories this app's installation can reach. Read over the app JWT,
    /// because an installation token is already narrowed to one repository.
    pub async fn github_repositories(&self) -> Result<Vec<GithubRepo>> {
        let app = self
            .stored_app(PROVIDER, KIND_GITHUB_APP)
            .await?
            .ok_or_else(|| {
                // Two very different situations reach this line, and the user's fix
                // differs: paste a key, or replace a key whose vault will not open.
                anyhow!(
                    "no usable GitHub app is stored. Paste the app id and its private key in Settings (replacing any stored value), install the app on the repositories you want, then try again."
                )
            })?;
        let jwt = github::mint_token(&app.app_id, &app.private_key)?;
        github::list_repositories(&github::http_client(), &jwt).await
    }

    /// Where the app is installed, and what each installation grants against
    /// what Hulahoop needs. Empty when no app is stored or its key cannot sign.
    pub async fn github_installations(&self) -> Result<Vec<GithubInstallation>> {
        let Some(jwt) = self.github_token().await? else {
            return Ok(Vec::new());
        };
        github::installations_at(&github::http_client(), &self.github_api, &jwt).await
    }

    // ---- workspaces ----------------------------------------------------------

    /// A workspace is the top of the tree: projects live in it, and an issue that
    /// belongs to no project is still filed here, keyed by the workspace prefix.
    /// The person who makes it (`by`) becomes an owner, or they could not open
    /// what they made; the machine account does too, because the runner and
    /// the agents act as it.
    pub async fn create_workspace(
        &self,
        name: &str,
        prefix: Option<&str>,
        by: Option<Uuid>,
    ) -> Result<Workspace> {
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
        let members = MemberService::new(&self.db);
        if let Some(person) = by {
            members.add_owner(id, person).await?;
        }
        if let Ok(user) = self.db.local_user_id().await {
            members.add_owner(id, user).await?;
        }
        SkillService::new(&self.db).seed_release_notes(id).await?;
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
            IssueService::new(&self.db)
                .rekey_workspace(id, &prefix)
                .await?;
        }
        workspaces.get(id).await
    }

    /// Why `unlink_repo` would refuse this repository, in the words it would
    /// refuse with; `None` when it would unlink it. Open tasks are named
    /// before run history.
    pub async fn unlink_refusal(&self, repo_id: Uuid) -> Result<Option<String>> {
        let open = IssueService::new(&self.db)
            .unfinished_in_repo(repo_id)
            .await?;
        if open > 0 {
            let (noun, verb) = if open == 1 {
                ("task", "uses")
            } else {
                ("tasks", "use")
            };
            return Ok(Some(format!(
                "{open} open {noun} still {verb} this repository. Finish or move them first."
            )));
        }
        let runs = RunService::new(&self.db).count_in_repo(repo_id).await?;
        if runs > 0 {
            return Ok(Some(
                "This repository has run history, which unlinking would delete.".to_string(),
            ));
        }
        Ok(None)
    }

    /// Unlink a repository from its project. Open tasks still work in it, and
    /// a repository with runs carries their history (deleting it would cascade
    /// to those runs), so either blocks the unlink. Finished tasks without
    /// runs just lose the link.
    pub async fn unlink_repo(&self, repo_id: Uuid) -> Result<Project> {
        let project_id = RepoService::new(&self.db).get(repo_id).await?.project_id;
        if let Some(refusal) = self.unlink_refusal(repo_id).await? {
            bail!(refusal);
        }
        let tx = self.db.orm.begin().await?;
        IssueService::leave_repo_in(&tx, repo_id).await?;
        MemoryService::forget_repository_in(&tx, repo_id).await?;
        RepoService::delete_in(&tx, repo_id).await?;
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
        IssueService::new(&self.db)
            .rekey_project(project_id, &prefix)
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
            Some(id) => ProjectService::new(&self.db).get(id).await?.key_prefix(),
            None => {
                let workspace = WorkspaceService::new(&self.db).get(workspace_id).await?;
                workspace.default_prefix
            }
        };
        let issues = IssueService::new(&self.db);
        let highest = issues.highest_number(workspace_id, project_id).await?;
        // A task moved to another project keeps its key, so the next number
        // here may already be taken; skip past it.
        let mut number = highest.unwrap_or(0) + 1;
        loop {
            let key = format!("{prefix}-{number}");
            let taken = issues.key_taken(&key).await?;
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
            let issue = IssueService::new(&self.db).get(issue_id).await?;
            if milestone.workspace_id != issue.workspace_id {
                bail!("that milestone belongs to another workspace");
            }
        }
        IssueService::new(&self.db)
            .set_milestone(issue_id, milestone_id)
            .await?;
        IssueService::new(&self.db).get(issue_id).await
    }
}

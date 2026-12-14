//! A repository's recorded environment and commands: who set each, the
//! environments a person can choose from, an owner's correction, and the
//! tool folders its runs may read; its GitHub name, why its last fetch failed,
//! and whether a GitHub repository has any commits.

use super::releases::{ReleasePreview, RepoReleases};
use super::{engine, owner_only, releases, signed_in};
use crate::engine::Engine;
use crate::github;
use crate::github::{Github, TokenScope};
use crate::model::Repo;
use crate::services::repos::settings::{Edit, Recording};
use crate::services::repos::tool_folders::ToolFolder;
use crate::services::{IssueService, RepoService, RunnerJobService};
use anyhow::{anyhow, Result};
use async_graphql::{ComplexObject, Context, SimpleObject, ID};
use hulahoop_core::environment;
use uuid::Uuid;

/// The task that onboards a repository, as its row shows it.
#[derive(SimpleObject)]
pub struct RepoOnboarding {
    pub issue_id: Uuid,
    pub issue_key: String,
    pub status: String,
}

/// An environment a repository can use, as the server knows it.
#[derive(SimpleObject)]
pub struct EnvironmentChoice {
    /// The name the repository stores, such as `flake`.
    pub name: String,
    /// How it is shown to a person, such as "nix flake".
    pub label: String,
    /// Whether a repository in it records tool folders and cache variables.
    pub records_tools: bool,
}

#[ComplexObject]
impl Repo {
    /// Who set the environment and each command, and when. A field with no
    /// recording was never recorded.
    async fn recordings(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<Recording>> {
        Ok(RepoService::new(&engine(ctx).db)
            .recordings(self.id)
            .await?)
    }

    /// The task that onboards it, newest first; `None` until its first fetch
    /// files one.
    async fn onboarding(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<RepoOnboarding>> {
        let task = IssueService::new(&engine(ctx).db)
            .onboarding_of(self.id)
            .await?;
        Ok(task.map(|task| RepoOnboarding {
            issue_id: task.id,
            issue_key: task.issue_key,
            status: task.status,
        }))
    }

    /// Why unlinking it would be refused, in the words `unlinkRepo` would use;
    /// `null` when it would not be.
    async fn unlink_refusal(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<String>> {
        Ok(engine(ctx).unlink_refusal(self.id).await?)
    }

    /// Its releases, what each holds, and what is merged and not released.
    async fn releases(&self, ctx: &Context<'_>) -> async_graphql::Result<RepoReleases> {
        releases::releases(ctx, self.id).await
    }

    /// What a release made at `commit` (the newest commit of the base when
    /// omitted or the base's name) would hold, with notes leaving `leftOut`
    /// aside.
    async fn release_preview(
        &self,
        ctx: &Context<'_>,
        commit: Option<String>,
        #[graphql(default = false)] prerelease: bool,
        #[graphql(default)] left_out: Vec<ID>,
    ) -> async_graphql::Result<ReleasePreview> {
        releases::preview(ctx, self.id, commit, prerelease, &left_out).await
    }

    /// `owner/name` when it is on GitHub.
    #[graphql(name = "fullName")]
    async fn github_full_name(&self) -> Option<String> {
        self.full_name()
    }

    /// Why its newest finished fetch failed; `null` when it succeeded or
    /// none has finished yet.
    async fn fetch_problem(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<String>> {
        Ok(RunnerJobService::new(&engine(ctx).db)
            .last_fetch_problem(self.id)
            .await?)
    }

    /// The folders on the runner's machine its runs may read, whatever their
    /// state, oldest first.
    async fn tool_folders(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<ToolFolder>> {
        Ok(RepoService::new(&engine(ctx).db)
            .tool_folders(self.id)
            .await?)
    }
}

/// Whether the GitHub repository `full_name` (`owner/name`) has no commits,
/// asked with an installation token of that repository. A repository GitHub
/// does not show, or no GitHub app, is an error.
pub(super) async fn github_repo_empty(engine: &Engine, full_name: &str) -> Result<bool> {
    let (owner, name) = full_name
        .trim()
        .split_once('/')
        .filter(|(owner, name)| !owner.is_empty() && !name.is_empty())
        .ok_or_else(|| anyhow!("`{full_name}` is not owner/name"))?;
    let jwt = engine
        .github_token()
        .await?
        .ok_or_else(|| anyhow!("no GitHub app is connected"))?;
    let token = github::installation_token_at(
        &github::http_client(),
        &engine.github_api,
        &jwt,
        owner,
        name,
        &TokenScope::clone(),
    )
    .await?;
    let has_commits = Github::new(&engine.github_api, &token)
        .has_commits(owner, name)
        .await?;
    Ok(!has_commits)
}

/// Every environment a repository can record, in the order detection tries them.
pub(super) fn environments() -> Vec<EnvironmentChoice> {
    environment::kinds()
        .iter()
        .map(|kind| EnvironmentChoice {
            name: kind.name.to_string(),
            label: kind.label.to_string(),
            records_tools: kind.records_tools,
        })
        .collect()
}

/// An owner sets the fields given; a run never replaces what they set.
pub(super) async fn set_settings(
    ctx: &Context<'_>,
    id: Uuid,
    edit: Edit,
) -> async_graphql::Result<Repo> {
    owner_only(ctx).await?;
    let user = signed_in(ctx)?;
    let repos = RepoService::new(&engine(ctx).db);
    repos.set_by_person(id, user, edit).await?;
    Ok(repos.get(id).await?)
}

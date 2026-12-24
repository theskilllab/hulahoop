//! Setup: what the workspace is made of and how it is wired.

use async_graphql::{Context, Object, ID};
use uuid::Uuid;

use crate::decisions::DecisionSetup;
use crate::github::{GithubInstallation, GithubRepo};
use crate::gql::repository::EnvironmentChoice;
use crate::gql::{access, engine, owner_only, reads, repository};
use crate::model::*;
use crate::models::{self, ModelOption};
use crate::services::{AgentService, MemoryService, ProjectService, RepoService, SkillService};
use crate::signin::{self, SignIn};
use crate::workflows::WorkflowDoc;

/// How the workspace is set up: connections, projects, repositories,
/// agents, models, skills, memory and the workflow.
#[derive(Default)]
pub(in crate::gql) struct SetupQueries;

#[Object]
impl SetupQueries {
    /// What the GitHub app can reach. Empty until an app is stored and installed.
    async fn github_repos(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<GithubRepo>> {
        engine(ctx)
            .github_repositories()
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    /// Whether the GitHub repository `owner/name` has no commits yet, so the
    /// link dialog can say its base branch will be created.
    async fn github_repo_empty(
        &self,
        ctx: &Context<'_>,
        full_name: String,
    ) -> async_graphql::Result<bool> {
        owner_only(ctx).await?;
        Ok(repository::github_repo_empty(engine(ctx), &full_name).await?)
    }

    /// Where the GitHub app is installed, and which needed permissions each
    /// installation grants. Empty until an app is stored.
    async fn github_installations(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Vec<GithubInstallation>> {
        engine(ctx)
            .github_installations()
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    /// Every provider the loop can act as, with whether the stored credential
    /// still works. This is the connections screen's one read.
    async fn connections(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<Connection>> {
        Ok(engine(ctx).connections().await?)
    }

    /// Who serves the decision model, which model, and what each source offers.
    async fn decision_setup(&self, ctx: &Context<'_>) -> async_graphql::Result<DecisionSetup> {
        Ok(engine(ctx).decision_setup().await?)
    }

    /// One OAuth sign-in as it stands; the Connectors screen polls this while
    /// the person signs in. `null` once it is forgotten.
    async fn sign_in(
        &self,
        ctx: &Context<'_>,
        sign_in_id: ID,
    ) -> async_graphql::Result<Option<SignIn>> {
        Ok(signin::status(engine(ctx), &sign_in_id)?)
    }

    async fn projects(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
    ) -> async_graphql::Result<Vec<Project>> {
        access::member(ctx, workspace_id).await?;
        Ok(ProjectService::new(&engine(ctx).db)
            .list(workspace_id)
            .await?)
    }

    async fn repos(&self, ctx: &Context<'_>, project_id: Uuid) -> async_graphql::Result<Vec<Repo>> {
        access::project(ctx, project_id).await?;
        Ok(RepoService::new(&engine(ctx).db)
            .of_project(project_id)
            .await?)
    }

    /// One repository; null for an unknown id or one of another workspace.
    async fn repo(&self, ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<Option<Repo>> {
        reads::repo(ctx, id).await
    }

    async fn agents(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
    ) -> async_graphql::Result<Vec<Agent>> {
        access::member(ctx, workspace_id).await?;
        Ok(AgentService::new(&engine(ctx).db)
            .list(workspace_id)
            .await?)
    }

    /// The environments a repository can use, to choose one from.
    async fn environments(&self) -> Vec<EnvironmentChoice> {
        repository::environments()
    }

    /// What a harness can run, read from the harness's own catalogue: pi reports the
    /// providers this machine is signed in to, Claude Code is asked for its list.
    /// Pi also lists the models of every connected connector.
    async fn models(
        &self,
        ctx: &Context<'_>,
        harness: String,
    ) -> async_graphql::Result<Vec<ModelOption>> {
        let engine = engine(ctx);
        if harness == "claude_code" {
            // The login a run would get, when it is one the environment carries.
            let credential = engine
                .agent_credential(hulahoop_core::Adapter::ClaudeCode, None, None)
                .await?;
            return Ok(models::claude_catalogue(&engine.claude_bin, &credential.env).await);
        }
        if harness != "pi" {
            return Ok(models::catalogue(&harness));
        }
        let connected = engine.connected_pi_providers().await?;
        Ok(models::pi_catalogue(&engine.pi_bin, &connected).await)
    }

    /// The workspace's reusable knowledge.
    /// Where each of the workspace's skills is loaded.
    async fn skill_usage(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
    ) -> async_graphql::Result<Vec<SkillUsage>> {
        access::member(ctx, workspace_id).await?;
        Ok(SkillService::new(&engine(ctx).db)
            .usage(workspace_id)
            .await?)
    }

    async fn skills(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
    ) -> async_graphql::Result<Vec<Skill>> {
        access::member(ctx, workspace_id).await?;
        Ok(SkillService::new(&engine(ctx).db)
            .list(workspace_id)
            .await?)
    }

    /// What the workspace's agents remember, newest change first. `scope` and
    /// `query` narrow the list; archived notes show only on request.
    async fn memories(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        scope: Option<String>,
        query: Option<String>,
        include_archived: Option<bool>,
    ) -> async_graphql::Result<Vec<Memory>> {
        let user = access::member(ctx, workspace_id).await?;
        Ok(MemoryService::new(&engine(ctx).db)
            .list_for(
                workspace_id,
                user,
                scope.as_deref(),
                query.as_deref(),
                include_archived.unwrap_or(false),
            )
            .await?)
    }

    /// The document that drives the board.
    async fn workflow(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
    ) -> async_graphql::Result<WorkflowDoc> {
        access::member(ctx, workspace_id).await?;
        Ok(engine(ctx).workflow(workspace_id).await?)
    }

    async fn preflight(
        &self,
        ctx: &Context<'_>,
        project_id: Uuid,
    ) -> async_graphql::Result<Vec<AgentPreflight>> {
        access::project(ctx, project_id).await?;
        Ok(AgentService::new(&engine(ctx).db)
            .preflights_in_project(project_id)
            .await?)
    }
}

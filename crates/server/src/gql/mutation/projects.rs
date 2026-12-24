//! Projects and milestones.

use async_graphql::{Context, Object};
use sea_orm::TransactionTrait;
use uuid::Uuid;

use super::remote_url_to_clone;
use crate::engine::Engine;
use crate::gql::{access, engine, owner_only};
use crate::model::*;
use crate::services::projects::{check_color, NewProject};
use crate::services::repos::NewRepo;
use crate::services::{MilestoneService, ProjectService, RepoService, RunnerJobService};

/// Projects, their prefix and colour, and milestones.
#[derive(Default)]
pub(in crate::gql) struct ProjectMutations;

#[Object]
impl ProjectMutations {
    async fn rename_project(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
        name: String,
    ) -> async_graphql::Result<Project> {
        owner_only(ctx).await?;
        ProjectService::new(&engine(ctx).db)
            .rename(id, &name)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    async fn create_project(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        name: String,
        prefix: Option<String>,
        color: Option<String>,
        repos: Option<Vec<NewRepoInput>>,
    ) -> async_graphql::Result<Project> {
        // A repository is a clone target on the host, so only an owner may attach one.
        if repos.as_ref().is_some_and(|repos| !repos.is_empty()) {
            owner_only(ctx).await?;
        }
        let engine = engine(ctx);
        let id = Uuid::now_v7();
        // The prefix is what an issue is called by, so it is a decision made when
        // the project is made — with the project's own name as the first guess.
        let prefix = match prefix {
            Some(raw) => Engine::normalise_prefix(&raw)
                .map_err(|e| async_graphql::Error::new(e.to_string()))?,
            None => Engine::derive_prefix(&name),
        };
        let color = match color {
            Some(color) => {
                check_color(&color)?;
                color
            }
            None => ProjectService::new(&engine.db)
                .next_color(workspace_id)
                .await?
                .to_string(),
        };
        let repos = repos
            .unwrap_or_default()
            .into_iter()
            .map(|repo| {
                Ok((
                    repo.name,
                    remote_url_to_clone(&repo.remote_url)?,
                    repo.base_bookmark,
                ))
            })
            .collect::<async_graphql::Result<Vec<_>>>()?;
        let taken = ProjectService::new(&engine.db)
            .find_by_prefix(workspace_id, &prefix)
            .await?;
        if taken.is_some() {
            return Err(async_graphql::Error::new(format!(
                "the prefix {prefix} is already used by another project in this workspace"
            )));
        }
        // The project and its repositories save together or not at all.
        let tx = engine.db.orm.begin().await?;
        ProjectService::create_in(
            &tx,
            NewProject {
                id,
                workspace_id,
                name: &name,
                prefix: &prefix,
                color: &color,
            },
        )
        .await?;
        let mut repo_ids = Vec::new();
        for (repo_name, remote_url, base_bookmark) in &repos {
            let repo_id = RepoService::create_in(
                &tx,
                NewRepo {
                    project_id: id,
                    name: repo_name,
                    remote_url,
                    vcs: "jj",
                    base_bookmark: base_bookmark.as_deref().unwrap_or("main"),
                },
            )
            .await?;
            repo_ids.push(repo_id);
        }
        tx.commit().await?;
        for repo_id in repo_ids {
            RunnerJobService::new(&engine.db)
                .queue(repo_id, None, "fetch", serde_json::json!({}))
                .await?;
        }
        Ok(ProjectService::new(&engine.db).get(id).await?)
    }

    async fn update_project(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
        name: Option<String>,
        color: Option<String>,
    ) -> async_graphql::Result<Project> {
        owner_only(ctx).await?;
        ProjectService::new(&engine(ctx).db)
            .update(id, name.as_deref(), color.as_deref())
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    async fn set_project_prefix(
        &self,
        ctx: &Context<'_>,
        project_id: Uuid,
        prefix: String,
    ) -> async_graphql::Result<Project> {
        owner_only(ctx).await?;
        Ok(engine(ctx).set_project_prefix(project_id, &prefix).await?)
    }

    async fn create_milestone(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
        title: String,
        body: Option<String>,
        target_date: Option<String>,
    ) -> async_graphql::Result<Milestone> {
        access::member(ctx, workspace_id).await?;
        if let Some(project_id) = project_id {
            access::project(ctx, project_id).await?;
        }
        Ok(MilestoneService::new(&engine(ctx).db)
            .create(
                workspace_id,
                project_id,
                title,
                body.unwrap_or_default(),
                target_date,
            )
            .await?)
    }

    async fn update_milestone(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
        title: Option<String>,
        body: Option<String>,
        status: Option<String>,
        target_date: Option<String>,
    ) -> async_graphql::Result<Milestone> {
        access::milestone(ctx, id).await?;
        Ok(MilestoneService::new(&engine(ctx).db)
            .update(id, title, body, status, target_date)
            .await?)
    }

    async fn set_issue_milestone(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
        milestone_id: Option<Uuid>,
    ) -> async_graphql::Result<Issue> {
        access::task(ctx, issue_id).await?;
        if let Some(milestone_id) = milestone_id {
            access::milestone(ctx, milestone_id).await?;
        }
        Ok(engine(ctx)
            .set_issue_milestone(issue_id, milestone_id)
            .await?)
    }
}

/// A repository to link in the same save as `createProject`.
#[derive(async_graphql::InputObject)]
struct NewRepoInput {
    name: String,
    remote_url: String,
    base_bookmark: Option<String>,
}

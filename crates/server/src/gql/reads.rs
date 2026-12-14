//! Reads of one thing by id. A thing of a workspace the caller is not a
//! member of reads as `null`, the same as an id that does not exist, so an
//! outsider cannot learn which ids are real.

use super::{access, engine, signed_in};
use crate::model::{Artifact, Issue, Milestone, Repo, Run};
use crate::services::{
    ArtifactService, IssueService, MilestoneService, ProjectService, RepoService, RunService,
};
use async_graphql::Context;
use uuid::Uuid;

/// `row` when the caller is a member of `workspace_id`, `None` otherwise.
async fn if_seen<T>(
    ctx: &Context<'_>,
    workspace_id: Uuid,
    row: T,
) -> async_graphql::Result<Option<T>> {
    Ok(access::sees(ctx, workspace_id).await?.then_some(row))
}

/// `Query.issue`: one task.
pub(super) async fn issue(ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<Option<Issue>> {
    signed_in(ctx)?;
    let Some(issue) = IssueService::new(&engine(ctx).db).find(id).await? else {
        return Ok(None);
    };
    if_seen(ctx, issue.workspace_id, issue).await
}

/// `Query.run`: one run. A run whose task is gone belongs to no workspace and
/// reads as `null`.
pub(super) async fn run(ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<Option<Run>> {
    signed_in(ctx)?;
    let db = &engine(ctx).db;
    let Some(run) = RunService::new(db).find(id).await? else {
        return Ok(None);
    };
    let Some(issue) = IssueService::new(db).find(run.issue_id).await? else {
        return Ok(None);
    };
    if_seen(ctx, issue.workspace_id, run).await
}

/// `Query.milestone`: one milestone.
pub(super) async fn milestone(
    ctx: &Context<'_>,
    id: Uuid,
) -> async_graphql::Result<Option<Milestone>> {
    signed_in(ctx)?;
    let Some(milestone) = MilestoneService::new(&engine(ctx).db).find(id).await? else {
        return Ok(None);
    };
    if_seen(ctx, milestone.workspace_id, milestone).await
}

/// `Query.artifact`: one artifact.
pub(super) async fn artifact(
    ctx: &Context<'_>,
    id: Uuid,
) -> async_graphql::Result<Option<Artifact>> {
    signed_in(ctx)?;
    let Some(artifact) = ArtifactService::new(&engine(ctx).db).find(id).await? else {
        return Ok(None);
    };
    if_seen(ctx, artifact.workspace_id, artifact).await
}

/// `Query.repo`: one repository, seen through its project's workspace.
pub(super) async fn repo(ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<Option<Repo>> {
    signed_in(ctx)?;
    let db = &engine(ctx).db;
    let Some(repo) = RepoService::new(db).find(id).await? else {
        return Ok(None);
    };
    let Some(project) = ProjectService::new(db).find(repo.project_id).await? else {
        return Ok(None);
    };
    if_seen(ctx, project.workspace_id, repo).await
}

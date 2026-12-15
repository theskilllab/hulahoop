//! Who may touch what through GraphQL: a signed-in person who is a member of
//! the workspace the row belongs to. Any member passes; owner-only actions are
//! checked elsewhere.
//!
//! Two kinds of refusal. A call that names a workspace is told plainly that the
//! caller is not a member. A call that names a task, run, project,
//! repository, milestone, artifact, artifact file or note gets the same answer
//! as for an id that does not exist, so an outsider cannot learn which ids are
//! real.

use super::{engine, signed_in};
use crate::model::{Artifact, ArtifactFile, Issue, Memory, Milestone, Project, Repo, Run};
use crate::services::{
    ArtifactService, IssueService, MemberService, MemoryService, MilestoneService, ProjectService,
    RepoService, RunService,
};
use async_graphql::{Context, Error};
use uuid::Uuid;

/// Whether the caller is a member of the workspace. A request with no
/// identity is refused before anything is read.
pub(super) async fn sees(ctx: &Context<'_>, workspace_id: Uuid) -> async_graphql::Result<bool> {
    let user = signed_in(ctx)?;
    Ok(MemberService::new(&engine(ctx).db)
        .is_member(workspace_id, user)
        .await?)
}

/// The caller's user id, when they are a member of the workspace.
pub(super) async fn member(ctx: &Context<'_>, workspace_id: Uuid) -> async_graphql::Result<Uuid> {
    let user = signed_in(ctx)?;
    if !sees(ctx, workspace_id).await? {
        return Err(Error::new("you are not a member of this workspace"));
    }
    Ok(user)
}

/// The task, when it exists and the caller is a member of its workspace.
pub(super) async fn task(ctx: &Context<'_>, issue_id: Uuid) -> async_graphql::Result<Issue> {
    signed_in(ctx)?;
    let refused = || Error::new(format!("no such task: {issue_id}"));
    let issue = IssueService::new(&engine(ctx).db)
        .find(issue_id)
        .await?
        .ok_or_else(refused)?;
    if !sees(ctx, issue.workspace_id).await? {
        return Err(refused());
    }
    Ok(issue)
}

/// The run, when it exists and the caller is a member of its task's workspace.
pub(super) async fn run(ctx: &Context<'_>, run_id: Uuid) -> async_graphql::Result<Run> {
    signed_in(ctx)?;
    let refused = || Error::new(format!("no such run: {run_id}"));
    let db = &engine(ctx).db;
    let run = RunService::new(db)
        .find(run_id)
        .await?
        .ok_or_else(refused)?;
    let issue = IssueService::new(db)
        .find(run.issue_id)
        .await?
        .ok_or_else(refused)?;
    if !sees(ctx, issue.workspace_id).await? {
        return Err(refused());
    }
    Ok(run)
}

/// The project, when it exists and the caller is a member of its workspace.
pub(super) async fn project(ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<Project> {
    signed_in(ctx)?;
    let refused = || Error::new(format!("no such project: {id}"));
    let project = ProjectService::new(&engine(ctx).db)
        .find(id)
        .await?
        .ok_or_else(refused)?;
    if !sees(ctx, project.workspace_id).await? {
        return Err(refused());
    }
    Ok(project)
}

/// The repository, when it exists and the caller is a member of its
/// project's workspace.
pub(super) async fn repo(ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<Repo> {
    signed_in(ctx)?;
    let refused = || Error::new(format!("no such repository: {id}"));
    let db = &engine(ctx).db;
    let repo = RepoService::new(db).find(id).await?.ok_or_else(refused)?;
    let project = ProjectService::new(db)
        .find(repo.project_id)
        .await?
        .ok_or_else(refused)?;
    if !sees(ctx, project.workspace_id).await? {
        return Err(refused());
    }
    Ok(repo)
}

/// The milestone, when it exists and the caller is a member of its workspace.
pub(super) async fn milestone(ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<Milestone> {
    signed_in(ctx)?;
    let refused = || Error::new(format!("no such milestone: {id}"));
    let milestone = MilestoneService::new(&engine(ctx).db)
        .find(id)
        .await?
        .ok_or_else(refused)?;
    if !sees(ctx, milestone.workspace_id).await? {
        return Err(refused());
    }
    Ok(milestone)
}

/// The artifact, when it exists and the caller is a member of its workspace.
pub(super) async fn artifact(ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<Artifact> {
    signed_in(ctx)?;
    let refused = || Error::new(format!("no such artifact: {id}"));
    let artifact = ArtifactService::new(&engine(ctx).db)
        .find(id)
        .await?
        .ok_or_else(refused)?;
    if !sees(ctx, artifact.workspace_id).await? {
        return Err(refused());
    }
    Ok(artifact)
}

/// The artifact file, when it exists and the caller is a member of its
/// artifact's workspace. Every refusal names the file, never its artifact, so
/// an outsider learns nothing about either.
pub(super) async fn artifact_file(
    ctx: &Context<'_>,
    id: Uuid,
) -> async_graphql::Result<ArtifactFile> {
    signed_in(ctx)?;
    let refused = || Error::new(format!("no such artifact file: {id}"));
    let artifacts = ArtifactService::new(&engine(ctx).db);
    let file = artifacts.find_file(id).await?.ok_or_else(refused)?;
    let artifact = artifacts
        .find(file.artifact_id)
        .await?
        .ok_or_else(refused)?;
    if !sees(ctx, artifact.workspace_id).await? {
        return Err(refused());
    }
    Ok(file)
}

/// The note, when the caller is a member of its workspace and it is shared or
/// their own. Another person's private note is refused with the same words as
/// a missing one, so a member cannot learn that it exists.
pub(super) async fn memory(ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<Memory> {
    let user = signed_in(ctx)?;
    let memories = MemoryService::new(&engine(ctx).db);
    if memories.workspace_for_member(id, user).await?.is_none() {
        return Err(Error::new(format!("no such memory: {id}")));
    }
    Ok(memories.get(id).await?)
}

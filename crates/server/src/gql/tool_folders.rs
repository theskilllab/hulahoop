//! An owner's hand on a repository's tool folders: adding one, deciding one a
//! run asked for, and removing one.

use super::{engine, owner_only, signed_in};
use crate::model::Repo;
use crate::services::RepoService;
use async_graphql::Context;
use uuid::Uuid;

/// An owner records a folder, approved by that act.
pub(super) async fn add(
    ctx: &Context<'_>,
    repo_id: Uuid,
    path: String,
    on_path: Vec<String>,
    why: Option<String>,
) -> async_graphql::Result<Repo> {
    owner_only(ctx).await?;
    let user = signed_in(ctx)?;
    let repos = RepoService::new(&engine(ctx).db);
    repos
        .add_tool_folder(repo_id, user, &path, &on_path, why.as_deref().unwrap_or(""))
        .await?;
    Ok(repos.get(repo_id).await?)
}

/// An owner approves or refuses a folder; the task that asked for it resumes
/// once every folder its run asked for is decided.
pub(super) async fn decide(
    ctx: &Context<'_>,
    id: Uuid,
    approve: bool,
) -> async_graphql::Result<Repo> {
    owner_only(ctx).await?;
    let user = signed_in(ctx)?;
    let engine = engine(ctx);
    let folder = engine.decide_tool_folder(id, user, approve).await?;
    Ok(RepoService::new(&engine.db).get(folder.repo_id).await?)
}

/// An owner forgets a folder.
pub(super) async fn remove(ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<Repo> {
    owner_only(ctx).await?;
    let repos = RepoService::new(&engine(ctx).db);
    let folder = repos.tool_folder(id).await?;
    repos.remove_tool_folder(id).await?;
    Ok(repos.get(folder.repo_id).await?)
}

//! Repositories and their tool folders.

use async_graphql::{Context, Object};
use std::path::Path;
use uuid::Uuid;

use crate::gql::{access, engine, owner_only, repository, tool_folders};
use crate::model::*;
use crate::services::releases::ReleaseHistoryService;
use crate::services::repos::settings::Edit;
use crate::services::repos::NewRepo;
use crate::services::{RepoService, RunnerJobService};

/// Linking, changing and fetching a repository, and its tool folders.
#[derive(Default)]
pub(in crate::gql) struct RepositoryMutations;

#[Object]
impl RepositoryMutations {
    /// Take a repository off its project. Refused while open tasks use it.
    async fn unlink_repo(&self, ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<Project> {
        owner_only(ctx).await?;
        engine(ctx)
            .unlink_repo(id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    /// Attach a repository by its url. Hulahoop clones it into a mirror under
    /// its data directory and every task works in a checkout of that mirror, so
    /// a checkout on this machine is never borrowed. Any url `jj git clone`
    /// accepts works, a local path included; pull requests need a GitHub one.
    /// `baseBookmark` (default `main`) is set before the first fetch is
    /// queued, because that fetch creates it in an empty repository.
    async fn add_repo(
        &self,
        ctx: &Context<'_>,
        project_id: Uuid,
        name: String,
        remote_url: String,
        vcs: Option<String>,
        base_bookmark: Option<String>,
    ) -> async_graphql::Result<Repo> {
        owner_only(ctx).await?;
        let engine = engine(ctx);
        let remote_url = remote_url_to_clone(&remote_url)?;
        let base_bookmark = base_bookmark
            .map(|base| base.trim().to_string())
            .filter(|base| !base.is_empty())
            .unwrap_or_else(|| "main".to_string());

        // A mirror is always cloned with jj (`jj git clone --colocate`), so a
        // repository is jj before it exists on disk.
        let vcs = vcs.unwrap_or_else(|| "jj".to_string());
        let repos = RepoService::new(&engine.db);
        let id = repos
            .create(NewRepo {
                project_id,
                name: &name,
                remote_url: &remote_url,
                vcs: &vcs,
                base_bookmark: &base_bookmark,
            })
            .await?;

        RunnerJobService::new(&engine.db)
            .queue(id, None, "fetch", serde_json::json!({}))
            .await?;

        Ok(repos.get(id).await?)
    }

    /// Rename a repository, change its base bookmark, or point it at another
    /// url. A new url forgets the mirror of the old one, so the next job clones
    /// the new url, and forgets the base learned from the old one.
    async fn update_repo(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
        name: Option<String>,
        base_bookmark: Option<String>,
        remote_url: Option<String>,
        description: Option<String>,
    ) -> async_graphql::Result<Repo> {
        owner_only(ctx).await?;
        let engine = engine(ctx);
        let repos = RepoService::new(&engine.db);
        if let Some(remote_url) = remote_url {
            let remote_url = remote_url_to_clone(&remote_url)?;
            let current = repos.get(id).await?.remote_url;
            if current.as_deref() != Some(remote_url.as_str()) {
                repos.set_remote(id, &remote_url).await?;
                ReleaseHistoryService::new(&engine.db).clear(id).await?;
                RunnerJobService::new(&engine.db)
                    .queue(id, None, "forget_mirror", serde_json::json!({}))
                    .await?;
                RunnerJobService::new(&engine.db)
                    .queue(id, None, "fetch", serde_json::json!({}))
                    .await?;
            }
        }
        if let Some(name) = name {
            repos.rename(id, &name).await?;
        }
        if let Some(bookmark) = base_bookmark {
            repos.set_base_bookmark(id, &bookmark).await?;
        }
        if let Some(description) = description {
            repos.set_description(id, &description).await?;
        }
        Ok(repos.get(id).await?)
    }

    /// An owner corrects a repository's environment or commands. An omitted
    /// argument leaves its field alone; an empty command means there is none.
    async fn set_repo_settings(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
        environment: Option<String>,
        setup_command: Option<String>,
        format_command: Option<String>,
        cache_variables: Option<String>,
    ) -> async_graphql::Result<Repo> {
        let edit = Edit {
            environment,
            setup: setup_command,
            format: format_command,
            cache_variables,
        };
        repository::set_settings(ctx, id, edit).await
    }

    async fn add_tool_folder(
        &self,
        ctx: &Context<'_>,
        repo_id: Uuid,
        path: String,
        on_path: Vec<String>,
        why: Option<String>,
    ) -> async_graphql::Result<Repo> {
        tool_folders::add(ctx, repo_id, path, on_path, why).await
    }

    async fn decide_tool_folder(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
        approve: bool,
    ) -> async_graphql::Result<Repo> {
        Box::pin(tool_folders::decide(ctx, id, approve)).await
    }

    async fn remove_tool_folder(&self, ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<Repo> {
        tool_folders::remove(ctx, id).await
    }

    async fn fetch_repo(&self, ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<Repo> {
        access::repo(ctx, id).await?;
        let engine = engine(ctx);
        RunnerJobService::new(&engine.db)
            .queue(id, None, "fetch", serde_json::json!({}))
            .await?;
        Ok(RepoService::new(&engine.db).get(id).await?)
    }
}

/// The url a repository is cloned from, checked before it reaches
/// `jj git clone`: a web, ssh, git or file url, an absolute path, or the
/// scp-like `user@host:path` form. Anything starting with `-` would be read as
/// an option, so it is refused even where the clone separates it with `--`.
pub(in crate::gql) fn remote_url_to_clone(raw: &str) -> async_graphql::Result<String> {
    let url = raw.trim();
    if url.is_empty() {
        return Err(async_graphql::Error::new(
            "attach a repository by its url; Hulahoop clones it from there",
        ));
    }
    let schemes = ["http://", "https://", "ssh://", "git://", "file://"];
    let with_scheme = schemes
        .iter()
        .any(|scheme| url.len() > scheme.len() && url.to_ascii_lowercase().starts_with(scheme));
    let scp_like = url.split_once(':').is_some_and(|(login, path)| {
        login
            .split_once('@')
            .is_some_and(|(user, host)| !user.is_empty() && !host.is_empty() && !host.contains('/'))
            && !path.is_empty()
    });
    let plain = !url.starts_with('-') && !url.chars().any(char::is_control);
    if plain && (with_scheme || Path::new(url).is_absolute() || scp_like) {
        Ok(url.to_string())
    } else {
        Err(async_graphql::Error::new(format!(
            "`{url}` is not a repository url Hulahoop can clone: use https://, ssh://, git:// or file://, an absolute path, or user@host:path"
        )))
    }
}

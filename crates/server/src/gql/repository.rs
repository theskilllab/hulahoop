//! A repository's recorded environment and commands: who set each, the
//! environments a person can choose from, an owner's correction, and the
//! tool folders its runs may read.

use super::{engine, owner_only, signed_in};
use crate::model::Repo;
use crate::services::repos::settings::{Edit, Recording};
use crate::services::repos::tool_folders::ToolFolder;
use crate::services::{IssueService, RepoService};
use async_graphql::{ComplexObject, Context, SimpleObject};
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

    /// The folders on the runner's machine its runs may read, whatever their
    /// state, oldest first.
    async fn tool_folders(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<ToolFolder>> {
        Ok(RepoService::new(&engine(ctx).db)
            .tool_folders(self.id)
            .await?)
    }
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

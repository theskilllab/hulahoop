//! A repository's recorded environment and commands: who set each, the
//! environments a person can choose from, and an owner's correction.

use super::{engine, owner_only, signed_in};
use crate::model::Repo;
use crate::services::repos::settings::{Edit, Recording};
use crate::services::RepoService;
use async_graphql::{ComplexObject, Context, SimpleObject};
use hulahoop_core::environment;
use uuid::Uuid;

/// An environment a repository can use, as the server knows it.
#[derive(SimpleObject)]
pub struct EnvironmentChoice {
    /// The name the repository stores, such as `flake`.
    pub name: String,
    /// How it is shown to a person, such as "nix flake".
    pub label: String,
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
}

/// Every environment a repository can record, in the order detection tries them.
pub(super) fn environments() -> Vec<EnvironmentChoice> {
    environment::kinds()
        .iter()
        .map(|kind| EnvironmentChoice {
            name: kind.name.to_string(),
            label: kind.label.to_string(),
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

//! Computed fields of an artifact, a project and an agent.

use crate::gql::engine;
use crate::model::*;
use crate::services::{ArtifactService, RepoService, SkillService};
use async_graphql::{ComplexObject, Context};

/// Nested reads stay on one screen's worth of data: the board asks for issues,
/// the detail screen asks for the rest.
#[ComplexObject]
impl Artifact {
    async fn files(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<ArtifactFile>> {
        Ok(ArtifactService::new(&engine(ctx).db).files(self.id).await?)
    }
}

#[ComplexObject]
impl Project {
    /// `BAL` in `BAL-15`: the prefix this project's task keys carry, derived
    /// from its name when none is stored.
    async fn prefix(&self) -> String {
        self.key_prefix()
    }

    /// The repositories of this project. A project holds one in v0, but the
    /// screen asks for the list and the spec models a list.
    async fn repos(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<Repo>> {
        Ok(RepoService::new(&engine(ctx).db)
            .of_project(self.id)
            .await?)
    }
}

#[ComplexObject]
impl Agent {
    /// The skills this agent carries, most relevant knowledge first by name.
    async fn skills(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<Skill>> {
        Ok(SkillService::new(&engine(ctx).db).of_agent(self.id).await?)
    }
}

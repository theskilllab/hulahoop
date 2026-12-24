//! GraphQL surface. Resolvers stay thin: every rule lives in [`crate::engine`],
//! so a mutation and a runner callback cannot disagree about the gate.

use async_graphql::{Context, MergedObject, Schema, SchemaBuilder, Subscription};
use uuid::Uuid;

use crate::auth::{self, AuthError, CurrentUser};
use crate::changes;
use crate::changes::heartbeat;
use crate::changes::WorkspaceChange;
use crate::engine::Engine;
use crate::pulls::RunDiff;
use crate::services::MemberService;
use async_graphql::dataloader::DataLoader;
use link_loader::LinkLoader;
use mutation::{
    AgentMutations, ArtifactMutations, ConnectionMutations, CostMutations, PeopleMutations,
    ProjectMutations, ProposalMutations, PullRequestMutations, ReleaseMutations,
    RepositoryMutations, RoutineMutations, SkillMutations, TaskMutations, TurnMutations,
    WorkspaceMutations,
};
use query::{
    PeopleQueries, PullRequestQueries, ReleaseQueries, RunQueries, SetupQueries, TaskQueries,
};
use std::sync::Arc;

pub type HulahoopSchema = Schema<Query, Mutation, SubscriptionRoot>;

/// The schema the server serves. A request carries its caller; the schema
/// carries none.
pub fn build_schema(engine: Arc<Engine>) -> HulahoopSchema {
    schema_builder(engine).finish()
}

/// The schema's data, loader and limits, before it is finished.
fn schema_builder(engine: Arc<Engine>) -> SchemaBuilder<Query, Mutation, SubscriptionRoot> {
    let links = DataLoader::new(LinkLoader::new(engine.clone()), tokio::spawn);
    Schema::build(Query::default(), Mutation::default(), SubscriptionRoot)
        .data(engine)
        .data(links)
        .limit_depth(12)
        .limit_complexity(2000)
}

pub fn engine<'a>(ctx: &'a Context<'a>) -> &'a Engine {
    ctx.data_unchecked::<Arc<Engine>>()
}

/// The person this request acts as, when the transport authenticated one.
fn actor(ctx: &Context<'_>) -> Option<Uuid> {
    ctx.data_opt::<CurrentUser>().map(|user| user.id)
}

/// The caller, or an error: the request carried no identity.
fn signed_in(ctx: &Context<'_>) -> async_graphql::Result<Uuid> {
    actor(ctx).ok_or_else(|| async_graphql::Error::new("sign in first"))
}

/// Fails unless the caller owns the workspace. Members work on the board;
/// credentials, agents, repositories, the workflow and workspaces are the
/// owner's, because they change what the server authenticates as and what
/// agents are told to do.
async fn owner_only(ctx: &Context<'_>) -> async_graphql::Result<()> {
    let db = &engine(ctx).db;
    let workspace = auth::primary_workspace(db).await?;
    auth::require_owner(db, signed_in(ctx)?, workspace)
        .await
        .map_err(auth_error)
}

fn auth_error(error: AuthError) -> async_graphql::Error {
    match error {
        AuthError::Invalid(message) | AuthError::Forbidden(message) => {
            async_graphql::Error::new(message)
        }
        AuthError::Unauthorized => async_graphql::Error::new("unauthorized"),
        AuthError::Internal(error) => async_graphql::Error::new(error.to_string()),
    }
}

// No doc comment here: the derive would make it the description of `Query`
// in the schema, which has none.
#[derive(MergedObject, Default)]
pub struct Query(
    PeopleQueries,
    SetupQueries,
    TaskQueries,
    RunQueries,
    PullRequestQueries,
    ReleaseQueries,
);

/// Named `Subscription` in the schema, like the contract; the Rust name only
/// avoids clashing with the derive.
pub struct SubscriptionRoot;

#[Subscription(name = "Subscription")]
impl SubscriptionRoot {
    /// A run's working diff: the current one at once, then every change, and
    /// the final one with `live: false` before the stream ends.
    async fn run_diff(
        &self,
        ctx: &Context<'_>,
        run_id: Uuid,
    ) -> async_graphql::Result<impl futures::Stream<Item = RunDiff>> {
        access::run(ctx, run_id).await?;
        let engine = ctx.data_unchecked::<Arc<Engine>>();
        Ok(engine.watch_diff(run_id).await?)
    }

    /// What changed in a workspace, as it changes: the tables, and the tasks
    /// and runs the changed rows belong to. It carries ids only, so a client
    /// reloads what it shows through its usual queries. Only a member may
    /// listen, and the stream ends when they stop being one.
    /// A quiet connection carries an empty change every 30 seconds, so a
    /// client that hears nothing for longer knows the connection is dead.
    async fn workspace_changes(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
    ) -> async_graphql::Result<impl futures::Stream<Item = WorkspaceChange>> {
        let user = signed_in(ctx)?;
        let db = &engine(ctx).db;
        if MemberService::new(db)
            .role(workspace_id, user)
            .await?
            .is_none()
        {
            return Err(async_graphql::Error::new(
                "you are not a member of this workspace",
            ));
        }
        let watched = changes::watch_workspace(&db.changes, db.pool.clone(), workspace_id, user);
        Ok(heartbeat::add(watched, heartbeat::QUIET))
    }
}

// No doc comment here: the derive would make it the description of
// `Mutation` in the schema, which has none.
//
// The largest resolvers box their future: the generated dispatch over every
// mutation keeps a stack slot per arm in an unoptimised build, so unboxed
// futures add up past a 2 MiB thread stack on macOS.
#[derive(MergedObject, Default)]
pub struct Mutation(
    PullRequestMutations,
    CostMutations,
    ProjectMutations,
    RepositoryMutations,
    WorkspaceMutations,
    SkillMutations,
    AgentMutations,
    ArtifactMutations,
    ConnectionMutations,
    TaskMutations,
    TurnMutations,
    PeopleMutations,
    RoutineMutations,
    ReleaseMutations,
    ProposalMutations,
);

mod access;
mod agent_activity;
mod comment_resume;
mod fields;
mod link_loader;
mod links;
mod lumi;
mod lumi_questions;
mod mutation;
mod proposals;
mod pull_upkeep;
mod query;
mod reads;
mod ready;
mod release_drafts;
mod release_notes;
mod releases;
mod repository;
mod routines;
mod send_on;
mod socket;
mod splits;
mod stuck;
#[cfg(test)]
pub(crate) mod testing;
mod tool_folders;
mod turn_readings;

pub use socket::{
    serve_websocket, socket_messages, BAD_TOKEN, CLOSE_FORBIDDEN, CLOSE_INIT_TIMEOUT,
    WS_INIT_TIMEOUT,
};

#[cfg(test)]
mod tests;

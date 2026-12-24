//! Routines.

use async_graphql::{Context, Object};
use uuid::Uuid;

use crate::gql::routines;
use crate::routines::routine::{Routine, RoutineEdit, RoutineFiring};

/// Changing, stopping, starting, running and deleting a routine.
#[derive(Default)]
pub(in crate::gql) struct RoutineMutations;

#[Object]
impl RoutineMutations {
    /// Change a routine; an argument left out stays as it is.
    #[allow(clippy::too_many_arguments)]
    async fn update_routine(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
        name: Option<String>,
        prompt: Option<String>,
        every: Option<String>,
        at: Option<String>,
        weekday: Option<String>,
    ) -> async_graphql::Result<Routine> {
        let edit = RoutineEdit {
            name,
            prompt,
            every,
            at,
            weekday,
        };
        routines::update(ctx, id, edit).await
    }

    /// Stop a routine running until it is started again.
    async fn stop_routine(&self, ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<Routine> {
        routines::stop(ctx, id).await
    }

    /// Start a stopped routine again.
    async fn start_routine(&self, ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<Routine> {
        routines::start(ctx, id).await
    }

    /// Run a routine now, whether it is active or stopped. A firing that
    /// could not start comes back `failed` with its reason.
    async fn run_routine_now(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
    ) -> async_graphql::Result<RoutineFiring> {
        routines::run_now(ctx, id).await
    }

    /// Delete a routine; it never runs again.
    async fn delete_routine(&self, ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<bool> {
        routines::delete(ctx, id).await
    }
}

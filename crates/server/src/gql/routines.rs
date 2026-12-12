//! Routines through GraphQL: the list, the changes the app's screens make,
//! running one now, its run history and the routines a Lumi reply made. There is no way to make one here: the
//! app has no form, a routine is made by asking Lumi. Each call goes through
//! the engine method its person tool calls, with the same refusals.

use super::{engine, signed_in};
use crate::model::Workspace;
use crate::routines::routine::{Routine, RoutineEdit, RoutineFiring};
use crate::services::{RoutineFiringService, RoutineService, UserService};
use async_graphql::{ComplexObject, Context, Result};
use uuid::Uuid;

#[ComplexObject]
impl Routine {
    /// The day of a weekly routine, in English and lower case; null when daily.
    async fn weekday(&self) -> Result<Option<String>> {
        Ok(self.schedule()?.weekday_name().map(str::to_string))
    }

    /// The schedule in a sentence.
    #[graphql(name = "schedule")]
    async fn told_schedule(&self) -> Result<String> {
        Ok(self.schedule()?.told())
    }

    /// The workspace's time zone the routine keeps time in; UTC when unset.
    async fn time_zone(&self, ctx: &Context<'_>) -> Result<String> {
        let zone = engine(ctx).time_zone_of(self.workspace_id).await?;
        Ok(zone.name().to_string())
    }

    /// Who the routine acts for; null once that person is gone.
    async fn for_name(&self, ctx: &Context<'_>) -> Result<Option<String>> {
        let Some(user) = self.created_by else {
            return Ok(None);
        };
        let found = UserService::new(&engine(ctx).db).find(user).await?;
        Ok(found.map(|user| user.name))
    }

    /// Whether the routine was deleted; only a reply's list still shows one.
    #[graphql(name = "deleted")]
    async fn is_deleted(&self) -> bool {
        self.deleted()
    }

    /// The run history, newest first; `limit` is kept within 1 to 100.
    async fn runs(
        &self,
        ctx: &Context<'_>,
        #[graphql(default = 20)] limit: i32,
    ) -> Result<Vec<RoutineFiring>> {
        let limit = i64::from(limit.clamp(1, 100));
        Ok(RoutineFiringService::new(&engine(ctx).db)
            .of_routine(self.id, limit)
            .await?)
    }

    /// The newest firing; null when the routine never fired.
    async fn last_run(&self, ctx: &Context<'_>) -> Result<Option<RoutineFiring>> {
        let newest = RoutineFiringService::new(&engine(ctx).db)
            .of_routine(self.id, 1)
            .await?;
        Ok(newest.into_iter().next())
    }
}

/// `Query.routines`: the workspace's routines, oldest first.
pub(super) async fn list(ctx: &Context<'_>, workspace_id: Uuid) -> Result<Vec<Routine>> {
    Ok(engine(ctx).routines(workspace_id, signed_in(ctx)?).await?)
}

pub(super) async fn update(ctx: &Context<'_>, id: Uuid, edit: RoutineEdit) -> Result<Routine> {
    Ok(engine(ctx)
        .update_routine(id, signed_in(ctx)?, edit)
        .await?)
}

pub(super) async fn stop(ctx: &Context<'_>, id: Uuid) -> Result<Routine> {
    Ok(engine(ctx).stop_routine(id, signed_in(ctx)?).await?)
}

pub(super) async fn start(ctx: &Context<'_>, id: Uuid) -> Result<Routine> {
    Ok(engine(ctx).start_routine(id, signed_in(ctx)?).await?)
}

/// `Mutation.runRoutineNow`: fires the routine now, active or stopped.
pub(super) async fn run_now(ctx: &Context<'_>, id: Uuid) -> Result<RoutineFiring> {
    Ok(engine(ctx).run_routine_now(id, signed_in(ctx)?).await?)
}

pub(super) async fn delete(ctx: &Context<'_>, id: Uuid) -> Result<bool> {
    engine(ctx).delete_routine(id, signed_in(ctx)?).await?;
    Ok(true)
}

pub(super) async fn set_time_zone(
    ctx: &Context<'_>,
    workspace_id: Uuid,
    zone: &str,
) -> Result<Workspace> {
    let by = signed_in(ctx)?;
    Ok(engine(ctx).set_time_zone(workspace_id, by, zone).await?)
}

/// The routines a Lumi job made, deleted ones too; none without a job.
pub(super) async fn created_by(ctx: &Context<'_>, job: Option<Uuid>) -> Result<Vec<Routine>> {
    let Some(job) = job else {
        return Ok(Vec::new());
    };
    Ok(RoutineService::new(&engine(ctx).db)
        .created_by_job(job)
        .await?)
}

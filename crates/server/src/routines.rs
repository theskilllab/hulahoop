//! Routines: a prompt Lumi is given on a schedule, in the workspace's time
//! zone, acting for the person who asked for it.

pub mod briefing;
mod checks;
mod clock;
pub mod firing;
pub mod routine;
pub mod schedule;

use crate::auth;
use crate::engine::Engine;
use crate::model::Workspace;
use crate::services::{MemberService, RoutineService, WorkspaceService};
use anyhow::{bail, Result};
use checks::{checked_name, checked_prompt};
use chrono::Utc;
use chrono_tz::Tz;
use routine::{NewRoutine, Routine, RoutineEdit};
use schedule::{zone_given, zone_named, Schedule};
use uuid::Uuid;

/// How many routines a workspace keeps that are not deleted.
const MOST_ROUTINES: i64 = 50;

impl Engine {
    /// The routine `named` stands for, by id or by name in `workspace`.
    /// Whatever keeps `by` from it, the answer is the same `no such routine`,
    /// so a stranger learns nothing.
    pub async fn routine_for(&self, by: Uuid, workspace: Uuid, named: &str) -> Result<Routine> {
        let named = named.trim();
        if let Ok(id) = Uuid::parse_str(named) {
            if RoutineService::new(&self.db).find(id).await?.is_some() {
                return self.routine_of(id, by).await;
            }
        }
        if self.is_member(workspace, by).await? {
            let found = RoutineService::new(&self.db)
                .named(workspace, named)
                .await?;
            if let Some(routine) = found {
                return Ok(routine);
            }
        }
        bail!("no such routine: {named}")
    }

    /// A workspace's routines, oldest first.
    pub async fn routines(&self, workspace: Uuid, by: Uuid) -> Result<Vec<Routine>> {
        self.require_member(workspace, by).await?;
        RoutineService::new(&self.db).list(workspace).await
    }

    /// Make a routine that acts for `by`. `job` is the Lumi job that asked
    /// for it, `None` when a person's token did.
    pub async fn create_routine(
        &self,
        workspace: Uuid,
        by: Uuid,
        new: NewRoutine,
        job: Option<Uuid>,
    ) -> Result<Routine> {
        self.require_member(workspace, by).await?;
        let name = checked_name(&new.name)?;
        let prompt = checked_prompt(&new.prompt)?;
        let schedule = Schedule::parse(&new.every, &new.at, new.weekday.as_deref())?;
        let service = RoutineService::new(&self.db);
        if service.count(workspace).await? >= MOST_ROUTINES {
            bail!("a workspace has at most {MOST_ROUTINES} routines");
        }
        self.refuse_taken_name(workspace, &name, None).await?;
        let now = Utc::now();
        let zone = self.time_zone_of(workspace).await?;
        let routine = Routine {
            id: Uuid::now_v7(),
            workspace_id: workspace,
            created_by: Some(by),
            created_job_id: job,
            name,
            prompt,
            every: schedule.every_name().into(),
            at: schedule.at_text(),
            weekday: schedule.weekday_number(),
            active: true,
            next_fire_at: Some(schedule.next_after(now, zone)?),
            deleted_at: None,
            created_at: now,
            updated_at: now,
        };
        service.insert(&routine).await?;
        service.get(routine.id).await
    }

    /// Change a routine; a field left out stays. A new schedule moves the
    /// next run of an active routine; a stopped one stays without one.
    pub async fn update_routine(&self, id: Uuid, by: Uuid, edit: RoutineEdit) -> Result<Routine> {
        let mut routine = self.routine_of(id, by).await?;
        if let Some(name) = &edit.name {
            routine.name = checked_name(name)?;
        }
        if let Some(prompt) = &edit.prompt {
            routine.prompt = checked_prompt(prompt)?;
        }
        let stored = routine.schedule()?;
        let weekday = edit.weekday.as_deref().or(stored.weekday_name());
        let schedule = Schedule::parse(
            edit.every.as_deref().unwrap_or(&routine.every),
            edit.at.as_deref().unwrap_or(&routine.at),
            weekday,
        )?;
        self.refuse_taken_name(routine.workspace_id, &routine.name, Some(id))
            .await?;
        if schedule != stored {
            routine.every = schedule.every_name().into();
            routine.at = schedule.at_text();
            routine.weekday = schedule.weekday_number();
            if routine.active {
                let zone = self.time_zone_of(routine.workspace_id).await?;
                routine.next_fire_at = Some(schedule.next_after(Utc::now(), zone)?);
            }
        }
        self.save_routine(&routine).await
    }

    /// Stop a routine running. Stopping a stopped one succeeds.
    pub async fn stop_routine(&self, id: Uuid, by: Uuid) -> Result<Routine> {
        let mut routine = self.routine_of(id, by).await?;
        (routine.active, routine.next_fire_at) = (false, None);
        self.save_routine(&routine).await
    }

    /// Start a stopped routine again. An active one is left as it is.
    pub async fn start_routine(&self, id: Uuid, by: Uuid) -> Result<Routine> {
        let mut routine = self.routine_of(id, by).await?;
        if routine.active {
            return Ok(routine);
        }
        let zone = self.time_zone_of(routine.workspace_id).await?;
        routine.active = true;
        routine.next_fire_at = Some(routine.schedule()?.next_after(Utc::now(), zone)?);
        self.save_routine(&routine).await
    }

    /// Delete a routine. It never runs again and leaves every list, but the
    /// job that made it still finds it.
    pub async fn delete_routine(&self, id: Uuid, by: Uuid) -> Result<Routine> {
        let mut routine = self.routine_of(id, by).await?;
        routine.deleted_at = Some(Utc::now());
        (routine.active, routine.next_fire_at) = (false, None);
        self.save_routine(&routine).await
    }

    /// The workspace's time zone; UTC until an owner sets one.
    pub async fn time_zone_of(&self, workspace: Uuid) -> Result<Tz> {
        let workspace = WorkspaceService::new(&self.db).get(workspace).await?;
        Ok(zone_named(workspace.time_zone.as_deref()))
    }

    /// Set the workspace's time zone; owner only. Every active routine's next
    /// run moves into the new zone.
    pub async fn set_time_zone(&self, workspace: Uuid, by: Uuid, zone: &str) -> Result<Workspace> {
        if let Err(refused) = auth::require_owner(&self.db, by, workspace).await {
            bail!("{}", auth::describe(&refused));
        }
        let zone = zone_given(zone)?;
        let updated = WorkspaceService::new(&self.db)
            .set_time_zone(workspace, zone.name())
            .await?;
        let service = RoutineService::new(&self.db);
        let now = Utc::now();
        for routine in service.active_in(workspace).await? {
            let next = routine.schedule()?.next_after(now, zone)?;
            service.set_next(routine.id, Some(next)).await?;
        }
        Ok(updated)
    }

    /// A routine `by` may change: not deleted, in a workspace `by` belongs to.
    async fn routine_of(&self, id: Uuid, by: Uuid) -> Result<Routine> {
        let found = RoutineService::new(&self.db).find(id).await?;
        if let Some(routine) = found.filter(|routine| !routine.deleted()) {
            if self.is_member(routine.workspace_id, by).await? {
                return Ok(routine);
            }
        }
        bail!("no such routine: {id}")
    }

    async fn save_routine(&self, routine: &Routine) -> Result<Routine> {
        let service = RoutineService::new(&self.db);
        service.save(routine).await?;
        service.get(routine.id).await
    }

    /// Refuses `name` when another routine of the workspace has it, in any case.
    async fn refuse_taken_name(
        &self,
        workspace: Uuid,
        name: &str,
        own: Option<Uuid>,
    ) -> Result<()> {
        let taken = RoutineService::new(&self.db).named(workspace, name).await?;
        match taken.filter(|other| Some(other.id) != own) {
            Some(other) => bail!(
                "there is already a routine named \"{}\"; pick another name or change that one",
                other.name
            ),
            None => Ok(()),
        }
    }

    async fn is_member(&self, workspace: Uuid, by: Uuid) -> Result<bool> {
        MemberService::new(&self.db).is_member(workspace, by).await
    }

    async fn require_member(&self, workspace: Uuid, by: Uuid) -> Result<()> {
        if !self.is_member(workspace, by).await? {
            bail!("you are not a member of this workspace");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;

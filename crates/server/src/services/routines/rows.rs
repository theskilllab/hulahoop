//! Stored routine and routine firing rows turned into what the services
//! hand out.

use crate::routines::routine::{Routine, RoutineFiring};
use crate::services::stored::stored_time;
use anyhow::Result;
use hulahoop_entity::routine_firings::Model;
use hulahoop_entity::routines::Model as RoutineRow;

impl TryFrom<RoutineRow> for Routine {
    type Error = anyhow::Error;

    fn try_from(row: RoutineRow) -> Result<Self> {
        Ok(Routine {
            active: row.active != 0,
            next_fire_at: row
                .next_fire_at
                .as_deref()
                .map(|at| stored_time(at, "a routine's next_fire_at"))
                .transpose()?,
            deleted_at: row
                .deleted_at
                .as_deref()
                .map(|at| stored_time(at, "a routine's deleted_at"))
                .transpose()?,
            created_at: stored_time(&row.created_at, "a routine's created_at")?,
            updated_at: stored_time(&row.updated_at, "a routine's updated_at")?,
            id: row.id,
            workspace_id: row.workspace_id,
            created_by: row.created_by,
            created_job_id: row.created_job_id,
            name: row.name,
            prompt: row.prompt,
            every: row.every,
            at: row.at,
            weekday: row.weekday,
        })
    }
}

impl TryFrom<Model> for RoutineFiring {
    type Error = anyhow::Error;

    fn try_from(row: Model) -> Result<Self> {
        Ok(RoutineFiring {
            due_at: stored_time(&row.due_at, "a routine firing's due_at")?,
            started_at: stored_time(&row.started_at, "a routine firing's started_at")?,
            finished_at: row
                .finished_at
                .as_deref()
                .map(|at| stored_time(at, "a routine firing's finished_at"))
                .transpose()?,
            id: row.id,
            routine_id: row.routine_id,
            workspace_id: row.workspace_id,
            trigger: row.trigger,
            status: row.status,
            reason: row.reason,
            job_id: row.job_id,
            message_id: row.message_id,
        })
    }
}

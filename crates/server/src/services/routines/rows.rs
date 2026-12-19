//! A stored routine firing row turned into what the service hands out.

use crate::routines::routine::RoutineFiring;
use crate::services::stored::stored_time;
use anyhow::Result;
use hulahoop_entity::routine_firings::Model;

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

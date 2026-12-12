//! A routine as stored, and what a person or Lumi writes to make or change one.

use crate::routines::schedule::Schedule;
use anyhow::Result;
use async_graphql::SimpleObject;
use chrono::{DateTime, Utc};
use uuid::Uuid;

/// A prompt Lumi is given on a schedule, for the person who asked for it.
#[derive(Debug, Clone, serde::Serialize, SimpleObject, sqlx::FromRow)]
#[graphql(complex)]
pub struct Routine {
    pub id: Uuid,
    pub workspace_id: Uuid,
    #[graphql(skip)]
    pub created_by: Option<Uuid>,
    #[graphql(skip)]
    pub created_job_id: Option<Uuid>,
    pub name: String,
    pub prompt: String,
    pub every: String,
    pub at: String,
    #[graphql(skip)]
    pub weekday: Option<i64>,
    pub active: bool,
    #[graphql(name = "nextRunAt")]
    pub next_fire_at: Option<DateTime<Utc>>,
    #[graphql(skip)]
    pub deleted_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    #[graphql(skip)]
    pub updated_at: DateTime<Utc>,
}

impl Routine {
    /// The stored schedule, read back.
    pub fn schedule(&self) -> Result<Schedule> {
        Schedule::stored(&self.every, &self.at, self.weekday)
    }

    /// Whether the routine was deleted.
    pub fn deleted(&self) -> bool {
        self.deleted_at.is_some()
    }
}

/// A routine as a person or Lumi writes it.
#[derive(Debug, Clone, Default)]
pub struct NewRoutine {
    pub name: String,
    pub prompt: String,
    pub every: String,
    pub at: String,
    pub weekday: Option<String>,
}

/// A change to a routine; a field left out stays as it is.
#[derive(Debug, Clone, Default)]
pub struct RoutineEdit {
    pub name: Option<String>,
    pub prompt: Option<String>,
    pub every: Option<String>,
    pub at: Option<String>,
    pub weekday: Option<String>,
}

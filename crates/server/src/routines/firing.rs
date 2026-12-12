//! A routine firing: a `lumi` runner job asked as the routine's person, and
//! its answer posted as the routine's report.

use crate::engine::Engine;
use crate::routines::routine::RoutineFiring;
use anyhow::Result;
use uuid::Uuid;

/// What made a routine fire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// Its time came.
    Schedule,
    /// A person asked for it now.
    RunNow,
}

impl Engine {
    /// Fire routine `id` now, at `by`'s request, active or stopped. Refused
    /// while a firing of it is running.
    pub async fn run_routine_now(&self, _id: Uuid, _by: Uuid) -> Result<RoutineFiring> {
        todo!("run_routine_now is not built yet")
    }
}

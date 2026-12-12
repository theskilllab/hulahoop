//! The routine clock: what fires when its time has come.

use crate::engine::Engine;
use crate::routines::routine::RoutineFiring;
use anyhow::Result;
use chrono::{DateTime, Utc};

impl Engine {
    /// Fire every routine due at `now`, and end firings stuck for 30 minutes.
    /// Returns the firings this tick wrote.
    pub async fn fire_due_routines(&self, _now: DateTime<Utc>) -> Result<Vec<RoutineFiring>> {
        todo!("fire_due_routines is not built yet")
    }
}

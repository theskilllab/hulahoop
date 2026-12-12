//! Routine firings: every read and write of the `routine_firings` table.

use crate::db::Db;
use crate::routines::routine::RoutineFiring;
use anyhow::Result;
use chrono::{DateTime, Utc};
use sqlx::SqliteConnection;
use uuid::Uuid;

/// Every read and write of a routine's firings.
pub struct RoutineFiringService<'a> {
    #[allow(dead_code)]
    db: &'a Db,
}

impl<'a> RoutineFiringService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// One firing; a missing one is an error.
    pub async fn get(&self, _id: Uuid) -> Result<RoutineFiring> {
        todo!("get is not built yet")
    }

    /// A routine's firings, newest first.
    pub async fn of_routine(&self, _routine: Uuid, _limit: i64) -> Result<Vec<RoutineFiring>> {
        todo!("of_routine is not built yet")
    }

    /// The routine's running firing, if one is.
    pub async fn running_of(&self, _routine: Uuid) -> Result<Option<RoutineFiring>> {
        todo!("running_of is not built yet")
    }

    /// Store a `running` firing; false when another of the routine runs.
    pub async fn start(&self, _firing: &RoutineFiring) -> Result<bool> {
        todo!("start is not built yet")
    }

    /// Store a firing that is already over (`skipped` or `failed`).
    pub async fn record(&self, _firing: &RoutineFiring) -> Result<()> {
        todo!("record is not built yet")
    }

    /// End a running firing, inside `connection`'s transaction; false when it
    /// was not running.
    pub async fn finish_in(
        _connection: &mut SqliteConnection,
        _id: Uuid,
        _status: &str,
        _reason: Option<&str>,
        _message: Option<Uuid>,
    ) -> Result<bool> {
        todo!("finish_in is not built yet")
    }

    /// Running firings started before `before`.
    pub async fn stuck(&self, _before: DateTime<Utc>) -> Result<Vec<RoutineFiring>> {
        todo!("stuck is not built yet")
    }
}

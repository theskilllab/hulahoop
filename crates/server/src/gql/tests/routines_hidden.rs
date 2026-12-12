//! Routines have no GraphQL surface yet: their person tools come first.

use super::build_schema;
use crate::db::Db;
use crate::engine::Engine;
use std::sync::Arc;
use std::{env, fs};
use uuid::Uuid;

/// The served schema has no `Routine` type and `Workspace` has no
/// `timeZone`, until the person tools that go with them land.
#[tokio::test]
async fn the_schema_shows_no_routine_and_no_time_zone() {
    let directory = env::temp_dir().join(format!("hulahoop-routines-gql-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let sdl = build_schema(Arc::new(Engine::new(db))).sdl();
    let _ = fs::remove_dir_all(&directory);
    assert!(!sdl.contains("type Routine"), "no Routine type is served");
    assert!(!sdl.contains("nextRunAt"), "no routine field is served");
    assert!(!sdl.contains("timeZone"), "Workspace has no timeZone");
}

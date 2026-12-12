//! The app's GraphQL for routines: the type, the workspace's time zone and
//! the mutations of the screens to come, and no way to make a routine, since
//! the app has no form and a routine is made by asking Lumi.

use super::build_schema;
use crate::db::Db;
use crate::engine::Engine;
use std::sync::Arc;
use std::{env, fs};
use uuid::Uuid;

/// The served schema has `Routine` with its run history, `RoutineFiring`,
/// `Workspace.timeZone`, the list, the six mutations and
/// `LumiMessage.createdRoutines`, and no `createRoutine`.
#[tokio::test]
async fn the_schema_serves_routines_but_no_create_routine() {
    let directory = env::temp_dir().join(format!("hulahoop-routines-gql-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let sdl = build_schema(Arc::new(Engine::new(db))).sdl();
    let _ = fs::remove_dir_all(&directory);
    for served in [
        "type Routine",
        "timeZone: String\n",
        "routines(workspaceId: UUID!): [Routine!]!",
        "updateRoutine(",
        "stopRoutine(id: UUID!): Routine!",
        "startRoutine(id: UUID!): Routine!",
        "deleteRoutine(id: UUID!): Boolean!",
        "setWorkspaceTimeZone(workspaceId: UUID!, timeZone: String!): Workspace!",
        "createdRoutines: [Routine!]!",
        "runRoutineNow(id: UUID!): RoutineFiring!",
        "type RoutineFiring",
        "runs(limit: Int! = 20): [RoutineFiring!]!",
        "lastRun: RoutineFiring\n",
    ] {
        assert!(sdl.contains(served), "the schema serves {served:?}");
    }
    assert!(
        !sdl.contains("createRoutine"),
        "the app cannot make a routine"
    );
}

//! The routine person tools: the seven that change something are asked-only,
//! so a routine's Lumi can never make, change, stop, start, run or delete a
//! routine or set the time zone, while the two reads stay open to it. Each
//! refusal test first makes the same call from a conversation, so it cannot
//! pass against a tool that does not exist.

use crate::db::Db;
use crate::engine::Engine;
use crate::lumi::actions::told;
use crate::mcp::effects::{self, Effect, ASKED_ONLY};
use crate::mcp::lumi_caller::{LumiAsk, Origin};
use crate::mcp::tools::{self, Kind};
use crate::mcp::{run_call, Caller, Touched};
use crate::routines::routine::{NewRoutine, Routine, RoutineFiring};
use crate::services::{RoutineFiringService, RoutineService, WorkspaceService};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::{env, fs};
use uuid::Uuid;

/// The seven routine tools that change something.
const CHANGING: [&str; 7] = [
    "create_routine",
    "update_routine",
    "stop_routine",
    "start_routine",
    "delete_routine",
    "run_routine",
    "set_time_zone",
];

/// The two routine tools that only read.
const READING: [&str; 2] = ["list_routines", "read_routine"];

struct World {
    engine: Engine,
    workspace: Uuid,
    user: Uuid,
    routine: Routine,
    directory: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

/// One active daily routine, made by the workspace's owner.
async fn world() -> World {
    let directory = env::temp_dir().join(format!("hulahoop-mcp-routines-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let user = db.local_user_id().await.unwrap();
    let engine = Engine::new(db);
    let routine = engine
        .create_routine(
            workspace,
            user,
            new("Morning sweep", "daily", "09:00", None),
            None,
        )
        .await
        .unwrap();
    World {
        engine,
        workspace,
        user,
        routine,
        directory,
    }
}

fn new(name: &str, every: &str, at: &str, weekday: Option<&str>) -> NewRoutine {
    NewRoutine {
        name: name.into(),
        prompt: "Look over the open tasks and say which are stuck.".into(),
        every: every.into(),
        at: at.into(),
        weekday: weekday.map(str::to_string),
    }
}

impl World {
    fn lumi(&self, origin: Origin) -> Caller {
        Caller::Lumi {
            user: self.user,
            ask: LumiAsk {
                job: Uuid::now_v7(),
                workspace: self.workspace,
                origin,
            },
        }
    }

    /// `run_call` as `handle` makes it, after the tool is found and its
    /// arguments are validated, with what the call touched.
    async fn touched(
        &self,
        origin: Origin,
        name: &str,
        mut arguments: Value,
    ) -> (anyhow::Result<Value>, Touched) {
        arguments["workspace"] = json!(self.workspace.to_string());
        let tool = tools::find(Kind::Person, name, false)
            .unwrap_or_else(|| panic!("{name} is a person tool"));
        let args = tools::validate(tool, Some(&arguments)).unwrap();
        let mut touched = Touched::default();
        let result = run_call(&self.engine, &self.lumi(origin), name, &args, &mut touched).await;
        (result, touched)
    }

    /// The call from a conversation, which must succeed.
    async fn asked(&self, name: &str, arguments: Value) -> (Value, Touched) {
        let (result, touched) = self.touched(Origin::Conversation, name, arguments).await;
        let answer = result.unwrap_or_else(|error| panic!("{name} from a conversation: {error:#}"));
        (answer, touched)
    }

    /// The call from a routine, which must be refused as asked-only.
    async fn refused(&self, name: &str, arguments: Value) {
        let (result, _) = self.touched(Origin::Routine, name, arguments).await;
        let error = result.expect_err("a routine is refused");
        assert_eq!(format!("{error:#}"), ASKED_ONLY, "{name}");
    }

    async fn stored(&self, id: Uuid) -> Routine {
        RoutineService::new(&self.engine.db).get(id).await.unwrap()
    }

    async fn zone(&self) -> Option<String> {
        let service = WorkspaceService::new(&self.engine.db);
        service.get(self.workspace).await.unwrap().time_zone
    }

    async fn firings(&self) -> Vec<RoutineFiring> {
        let service = RoutineFiringService::new(&self.engine.db);
        service.of_routine(self.routine.id, 50).await.unwrap()
    }

    fn id(&self) -> String {
        self.routine.id.to_string()
    }
}

/// A routine's Lumi cannot make a routine; a conversation can, and its Undo
/// deletes the new routine by id.
#[tokio::test]
async fn create_routine_works_when_asked_and_is_refused_to_a_routine() {
    let w = world().await;
    let (answer, touched) = w
        .asked(
            "create_routine",
            json!({"name": "Daily recap", "prompt": "Sum up the day.", "every": "daily", "at": "18:00"}),
        )
        .await;
    assert_eq!(answer["name"], "Daily recap");
    let made = answer["id"].as_str().expect("the answer carries the id");
    let undo = touched.undo.expect("a made routine can be deleted again");
    assert_eq!(undo.tool, "delete_routine");
    assert_eq!(undo.arguments["routine"], made);
    assert_eq!(undo.arguments["workspace"], w.workspace.to_string());
    let before = w.engine.routines(w.workspace, w.user).await.unwrap().len();
    w.refused(
        "create_routine",
        json!({"name": "Night watch", "prompt": "Sum up the night.", "every": "daily", "at": "23:00"}),
    )
    .await;
    let after = w.engine.routines(w.workspace, w.user).await.unwrap().len();
    assert_eq!(after, before, "no routine was made");
}

/// A routine's Lumi cannot change a routine; a conversation can, and its
/// Undo puts back the former name, prompt, every and at.
#[tokio::test]
async fn update_routine_works_when_asked_and_is_refused_to_a_routine() {
    let w = world().await;
    let (answer, touched) = w
        .asked("update_routine", json!({"routine": w.id(), "at": "10:30"}))
        .await;
    assert_eq!(answer["at"], "10:30");
    let undo = touched.undo.expect("a change can be put back");
    assert_eq!(undo.tool, "update_routine");
    assert_eq!(
        undo.arguments,
        json!({
            "routine": w.id(),
            "workspace": w.workspace.to_string(),
            "name": "Morning sweep",
            "prompt": w.routine.prompt,
            "every": "daily",
            "at": "09:00",
        })
    );
    w.refused("update_routine", json!({"routine": w.id(), "at": "11:45"}))
        .await;
    assert_eq!(
        w.stored(w.routine.id).await.at,
        "10:30",
        "the row is unchanged"
    );
}

/// A routine's Lumi cannot stop a routine; a conversation can, and its Undo
/// starts it again.
#[tokio::test]
async fn stop_routine_works_when_asked_and_is_refused_to_a_routine() {
    let w = world().await;
    let (answer, touched) = w.asked("stop_routine", json!({"routine": w.id()})).await;
    assert_eq!(answer["active"], false);
    let undo = touched
        .undo
        .expect("an active routine stopped can be started");
    assert_eq!(
        (undo.tool, undo.arguments),
        (
            "start_routine",
            json!({"routine": w.id(), "workspace": w.workspace.to_string()})
        )
    );
    w.engine.start_routine(w.routine.id, w.user).await.unwrap();
    w.refused("stop_routine", json!({"routine": w.id()})).await;
    assert!(
        w.stored(w.routine.id).await.active,
        "the routine still runs"
    );
}

/// A routine's Lumi cannot start a routine; a conversation can, and its Undo
/// stops it again.
#[tokio::test]
async fn start_routine_works_when_asked_and_is_refused_to_a_routine() {
    let w = world().await;
    w.engine.stop_routine(w.routine.id, w.user).await.unwrap();
    let (answer, touched) = w.asked("start_routine", json!({"routine": w.id()})).await;
    assert_eq!(answer["active"], true);
    let undo = touched
        .undo
        .expect("a stopped routine started can be stopped");
    assert_eq!(
        (undo.tool, undo.arguments),
        (
            "stop_routine",
            json!({"routine": w.id(), "workspace": w.workspace.to_string()})
        )
    );
    w.engine.stop_routine(w.routine.id, w.user).await.unwrap();
    w.refused("start_routine", json!({"routine": w.id()})).await;
    assert!(
        !w.stored(w.routine.id).await.active,
        "the routine stays stopped"
    );
}

/// A routine's Lumi cannot run a routine now; a conversation can, offers no
/// Undo, and gets the firing back. With no harness the firing cannot start,
/// which is an answer, not an error: `failed` with its reason.
#[tokio::test]
async fn run_routine_works_when_asked_and_is_refused_to_a_routine() {
    let w = world().await;
    w.engine.stop_routine(w.routine.id, w.user).await.unwrap();
    let (answer, touched) = w.asked("run_routine", json!({"routine": w.id()})).await;
    assert_eq!(answer["routine"], "Morning sweep", "{answer}");
    assert_eq!(answer["status"], "failed", "{answer}");
    assert_eq!(
        answer["reason"], "Lumi has no harness yet. Pick one under Settings → Workspace.",
        "{answer}"
    );
    assert!(touched.undo.is_none(), "a run offers no Undo");
    let firings = w.firings().await;
    assert_eq!(firings.len(), 1, "the conversation's call fired once");
    assert_eq!(answer["firing"], firings[0].id.to_string());
    assert_eq!(firings[0].trigger, "run_now");
    w.refused("run_routine", json!({"routine": w.id()})).await;
    assert_eq!(w.firings().await.len(), 1, "the refused call fired nothing");
}

/// Stopping a stopped routine, or starting an active one, changes nothing,
/// so it offers no Undo.
#[tokio::test]
async fn stop_and_start_offer_no_undo_when_nothing_changed() {
    let w = world().await;
    let (_, touched) = w.asked("start_routine", json!({"routine": w.id()})).await;
    assert!(touched.undo.is_none(), "it was already active");
    w.engine.stop_routine(w.routine.id, w.user).await.unwrap();
    let (_, touched) = w.asked("stop_routine", json!({"routine": w.id()})).await;
    assert!(touched.undo.is_none(), "it was already stopped");
}

/// A routine's Lumi cannot delete a routine; a conversation can, answers with
/// the name, and offers no Undo.
#[tokio::test]
async fn delete_routine_works_when_asked_and_is_refused_to_a_routine() {
    let w = world().await;
    let other = w
        .engine
        .create_routine(
            w.workspace,
            w.user,
            new("Weekly plan", "weekly", "08:00", Some("monday")),
            None,
        )
        .await
        .unwrap();
    let (answer, touched) = w.asked("delete_routine", json!({"routine": w.id()})).await;
    assert_eq!(answer, json!({"deleted": "Morning sweep"}));
    assert!(touched.undo.is_none(), "a delete offers no Undo");
    assert!(w.stored(w.routine.id).await.deleted());
    w.refused("delete_routine", json!({"routine": other.id.to_string()}))
        .await;
    assert!(!w.stored(other.id).await.deleted(), "the routine is kept");
}

/// A routine's Lumi cannot set the time zone; a conversation can, and its
/// Undo sets the former zone, `UTC` when none was set.
#[tokio::test]
async fn set_time_zone_works_when_asked_and_is_refused_to_a_routine() {
    let w = world().await;
    let (answer, touched) = w
        .asked("set_time_zone", json!({"time_zone": "Asia/Jakarta"}))
        .await;
    assert_eq!(answer["time_zone"], "Asia/Jakarta");
    let undo = touched.undo.expect("a new zone can be put back");
    assert_eq!(
        (undo.tool, undo.arguments),
        (
            "set_time_zone",
            json!({"time_zone": "UTC", "workspace": w.workspace.to_string()})
        )
    );
    w.refused("set_time_zone", json!({"time_zone": "Europe/Paris"}))
        .await;
    assert_eq!(
        w.zone().await.as_deref(),
        Some("Asia/Jakarta"),
        "the zone stays"
    );
}

/// Setting the zone the workspace already has offers no Undo.
#[tokio::test]
async fn setting_the_same_time_zone_offers_no_undo() {
    let w = world().await;
    w.asked("set_time_zone", json!({"time_zone": "Asia/Jakarta"}))
        .await;
    let (_, touched) = w
        .asked("set_time_zone", json!({"time_zone": "Asia/Jakarta"}))
        .await;
    assert!(touched.undo.is_none());
}

/// A routine's Lumi may read the routines: listing and reading are open to it.
#[tokio::test]
async fn a_routine_may_list_and_read_routines() {
    let w = world().await;
    let (listed, _) = w.touched(Origin::Routine, "list_routines", json!({})).await;
    let listed = listed.expect("a routine may list routines");
    assert_eq!(listed["routines"][0]["name"], "Morning sweep");
    let (read, _) = w
        .touched(
            Origin::Routine,
            "read_routine",
            json!({"routine": "morning SWEEP"}),
        )
        .await;
    let read = read.expect("a routine may read a routine");
    assert_eq!(read["id"], w.id());
}

/// Each of the nine has its own entry; the two reads are reads and the seven
/// others are asked-only changes, `delete_routine` and `run_routine` never
/// undone.
#[test]
fn the_nine_routine_tools_declare_their_effects() {
    for tool in READING {
        assert!(effects::declared(tool), "{tool}");
        assert!(effects::reads(tool), "{tool} reads");
    }
    for tool in CHANGING {
        assert!(effects::declared(tool), "{tool}");
        assert!(!effects::reads(tool), "{tool} changes something");
        let Effect::Changes(change) = effects::effect(tool) else {
            panic!("{tool} is a change");
        };
        assert!(change.asked_only, "{tool} is asked-only");
        let never = matches!(change.undo, effects::Undo::Never);
        let undone_never = tool == "delete_routine" || tool == "run_routine";
        assert_eq!(never, undone_never, "{tool}");
    }
}

/// The panel's row for a routine Lumi made, and for a new time zone.
#[test]
fn the_routine_changes_are_told_in_a_sentence() {
    let created = json!({"name": "Daily recap", "prompt": "Sum up the day.", "every": "daily", "at": "18:00"});
    let told_create = told("create_routine", &created.to_string(), None, false).unwrap();
    assert_eq!(told_create.text, "Created the routine Daily recap");
    let zone = json!({"time_zone": "Asia/Jakarta"}).to_string();
    let told_zone = told("set_time_zone", &zone, None, false).unwrap();
    assert_eq!(told_zone.text, "Set the time zone to Asia/Jakarta");
    let run = json!({"routine": "Daily recap"}).to_string();
    let told_run = told("run_routine", &run, None, false).unwrap();
    assert_eq!(told_run.text, "Ran the routine Daily recap");
}

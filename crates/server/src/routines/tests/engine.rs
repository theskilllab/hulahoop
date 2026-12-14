//! Routines through `Engine`, on a real database: the contract every later
//! surface (person tools, GraphQL, the firing clock) calls.

use crate::db::{now_rfc3339, Db};
use crate::engine::Engine;
use crate::routines::routine::{NewRoutine, Routine, RoutineEdit};
use crate::services::RoutineService;
use anyhow::Result;
use chrono::{DateTime, Datelike, Duration, Timelike, Utc, Weekday};
use chrono_tz::Tz;
use std::path::PathBuf;
use std::{env, fs};
use uuid::Uuid;

const NAME_TAKEN: &str =
    "there is already a routine named \"Evening digest\"; pick another name or change that one";

struct World {
    engine: Engine,
    workspace: Uuid,
    owner: Uuid,
    member: Uuid,
    stranger: Uuid,
    directory: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

/// The local workspace with its owner, a member who is not an owner, and a
/// person who belongs to no workspace.
async fn world() -> World {
    let directory = env::temp_dir().join(format!("hulahoop-routines-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let owner = db.local_user_id().await.unwrap();
    let member = person(&db, "wren@example.test").await;
    sqlx::query(
        "insert into workspace_members (workspace_id, user_id, role) values (?, ?, 'member')",
    )
    .bind(workspace)
    .bind(member)
    .execute(&db.pool)
    .await
    .unwrap();
    let stranger = person(&db, "pell@example.test").await;
    let engine = Engine::new(db);
    World {
        engine,
        workspace,
        owner,
        member,
        stranger,
        directory,
    }
}

async fn person(db: &Db, email: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("insert into users (id, name, email, created_at) values (?, 'Wren', ?, ?)")
        .bind(id)
        .bind(email)
        .bind(now_rfc3339())
        .execute(&db.pool)
        .await
        .unwrap();
    id
}

fn daily(name: &str, at: &str) -> NewRoutine {
    let prompt = "Sum up what moved on the board today.".into();
    NewRoutine {
        name: name.into(),
        prompt,
        every: "daily".into(),
        at: at.into(),
        weekday: None,
    }
}

fn weekly(name: &str, at: &str, weekday: &str) -> NewRoutine {
    NewRoutine {
        every: "weekly".into(),
        weekday: Some(weekday.into()),
        ..daily(name, at)
    }
}

fn new_at(at: &str) -> RoutineEdit {
    RoutineEdit {
        at: Some(at.into()),
        ..RoutineEdit::default()
    }
}

fn new_name(name: &str) -> RoutineEdit {
    RoutineEdit {
        name: Some(name.into()),
        ..RoutineEdit::default()
    }
}

impl World {
    async fn try_create(&self, new: NewRoutine) -> Result<Routine> {
        self.engine
            .create_routine(self.workspace, self.member, new, None)
            .await
    }

    async fn create(&self, new: NewRoutine) -> Routine {
        self.try_create(new).await.unwrap()
    }

    async fn edit(&self, id: Uuid, edit: RoutineEdit) -> Result<Routine> {
        self.engine.update_routine(id, self.member, edit).await
    }

    async fn named(&self, named: &str) -> Result<Routine> {
        self.engine
            .routine_for(self.member, self.workspace, named)
            .await
    }

    /// `next_fire_at` exactly as the column holds it.
    async fn stored_next(&self, id: Uuid) -> Option<String> {
        sqlx::query_scalar("select next_fire_at from routines where id = ?")
            .bind(id)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }

    async fn names(&self) -> Vec<String> {
        let list = self
            .engine
            .routines(self.workspace, self.member)
            .await
            .unwrap();
        list.into_iter().map(|routine| routine.name).collect()
    }

    /// Every change a person can make, each made by `by`.
    async fn every_change(&self, id: Uuid, by: Uuid) -> [Result<Routine>; 4] {
        [
            self.engine.stop_routine(id, by).await,
            self.engine.start_routine(id, by).await,
            self.engine
                .update_routine(id, by, RoutineEdit::default())
                .await,
            self.engine.delete_routine(id, by).await,
        ]
    }
}

fn refusal(result: Result<Routine>) -> String {
    result.unwrap_err().to_string()
}

/// Whole seconds, UTC, written with `Z`: what HUL-218 compares as text.
fn assert_stamp(text: Option<String>) {
    let text = text.expect("an active routine has a next run");
    let shape = text.len() == 20 && text.ends_with('Z') && text.as_bytes()[10] == b'T';
    assert!(shape && text.parse::<DateTime<Utc>>().is_ok(), "{text}");
}

/// The next run lands on `hour:minute:00` UTC, within the next day.
fn runs_next_at(next: Option<DateTime<Utc>>, hour: u32, minute: u32) {
    let next = next.expect("an active routine has a next run");
    let now = Utc::now();
    assert!(
        next > now - Duration::seconds(5) && next <= now + Duration::days(1),
        "{next}"
    );
    assert_eq!(
        (next.hour(), next.minute(), next.second()),
        (hour, minute, 0),
        "{next}"
    );
}

/// A new routine is active, acts for the person who made it, remembers the
/// job that made it, and next runs in the future, stamped in whole seconds
/// with `Z` in the column. Name and prompt are stored trimmed.
#[tokio::test]
async fn create_stores_an_active_routine_for_its_creator() {
    let world = world().await;
    let job = Uuid::now_v7();
    let new = NewRoutine {
        name: "  Evening digest ".into(),
        prompt: "  Tell me what changed.  ".into(),
        ..daily("", "18:00")
    };
    let routine = world
        .engine
        .create_routine(world.workspace, world.member, new, Some(job))
        .await
        .unwrap();

    assert_eq!(routine.workspace_id, world.workspace);
    assert_eq!(
        (routine.created_by, routine.created_job_id),
        (Some(world.member), Some(job))
    );
    assert_eq!(
        (routine.name.as_str(), routine.prompt.as_str()),
        ("Evening digest", "Tell me what changed.")
    );
    assert_eq!(
        (routine.every.as_str(), routine.at.as_str(), routine.weekday),
        ("daily", "18:00", None)
    );
    assert!(routine.active && !routine.deleted());
    runs_next_at(routine.next_fire_at, 18, 0);
    let stored = world.stored_next(routine.id).await;
    assert_eq!(
        stored.as_deref().and_then(|s| s.parse().ok()),
        routine.next_fire_at
    );
    assert_stamp(stored);
}

/// A weekly routine stores its weekday as 1 (Monday) to 7 and its time
/// zero-padded, and next runs on that weekday.
#[tokio::test]
async fn a_weekly_routine_stores_its_weekday_as_a_number() {
    let world = world().await;
    let routine = world
        .create(weekly("Monday plan", "9:00", " Monday "))
        .await;
    assert_eq!(
        (routine.every.as_str(), routine.at.as_str(), routine.weekday),
        ("weekly", "09:00", Some(1))
    );
    assert_eq!(
        routine.schedule().unwrap().told(),
        "Weekly on Monday at 09:00"
    );
    assert_eq!(routine.next_fire_at.unwrap().weekday(), Weekday::Mon);
}

/// Each refusal sentence of create, exactly. Name is checked before
/// prompt, and prompt before the schedule; nothing refused is stored.
#[tokio::test]
async fn create_refuses_with_its_sentences() {
    let world = world().await;
    let blank_prompt = NewRoutine {
        prompt: "  ".into(),
        ..daily("Digest", "25:00")
    };
    let long_prompt = NewRoutine {
        prompt: "p".repeat(4001),
        ..daily("Digest", "18:00")
    };
    let hourly = NewRoutine {
        every: "hourly".into(),
        ..daily("Digest", "18:00")
    };
    let no_weekday = NewRoutine {
        weekday: None,
        ..weekly("Digest", "18:00", "")
    };
    let cases = [
        (daily("   ", "25:00"), "a routine needs a name"),
        (
            daily(&"n".repeat(81), "18:00"),
            "a routine's name is at most 80 characters",
        ),
        (
            blank_prompt,
            "a routine needs a prompt: what Lumi should do each time",
        ),
        (long_prompt, "a routine's prompt is at most 4000 bytes"),
        (hourly, "a routine runs daily or weekly"),
        (
            daily("Digest", " 6pm "),
            "6pm is not a time of day; write it as HH:MM, 24-hour, like 18:00",
        ),
        (no_weekday, "a weekly routine needs its weekday"),
        (
            weekly("Digest", "18:00", " Mon "),
            "Mon is not a weekday; write it in full, like monday",
        ),
    ];
    for (new, sentence) in cases {
        assert_eq!(refusal(world.try_create(new).await), sentence);
    }
    assert!(world.names().await.is_empty());

    let at_limits = NewRoutine {
        prompt: "p".repeat(4000),
        ..daily(&"é".repeat(80), "18:00")
    };
    world.create(at_limits).await;
}

/// A person outside the workspace can neither make nor list its routines.
#[tokio::test]
async fn a_non_member_can_neither_create_nor_list() {
    let world = world().await;
    let (engine, workspace, stranger) = (&world.engine, world.workspace, world.stranger);
    let created = engine
        .create_routine(workspace, stranger, daily("Digest", "18:00"), None)
        .await;
    assert_eq!(refusal(created), "you are not a member of this workspace");
    let listed = engine.routines(workspace, stranger).await.unwrap_err();
    assert_eq!(listed.to_string(), "you are not a member of this workspace");
}

/// A workspace holds 50 routines that are not deleted; the 51st is refused,
/// and deleting one makes room again.
#[tokio::test]
async fn the_fifty_first_routine_is_refused() {
    let world = world().await;
    let first = world.create(daily("Digest 0", "18:00")).await;
    for n in 1..50 {
        world.create(daily(&format!("Digest {n}"), "18:00")).await;
    }
    let refused = world.try_create(daily("Digest 50", "18:00")).await;
    assert_eq!(refusal(refused), "a workspace has at most 50 routines");
    world
        .engine
        .delete_routine(first.id, world.member)
        .await
        .unwrap();
    world.create(daily("Digest 50", "18:00")).await;
}

/// Names are unique in a workspace whatever their case; the refusal names
/// the routine as it is stored. A deleted routine frees its name, and
/// another workspace may use it.
#[tokio::test]
async fn a_name_is_unique_in_its_workspace_until_deleted() {
    let world = world().await;
    let first = world.create(daily("Evening digest", "18:00")).await;
    assert_eq!(
        refusal(world.try_create(daily("  EVENING DIGEST ", "07:00")).await),
        NAME_TAKEN
    );

    let elsewhere = world
        .engine
        .create_workspace("Garden club", Some("GC"), None)
        .await
        .unwrap();
    let new = daily("Evening digest", "18:00");
    world
        .engine
        .create_routine(elsewhere.id, world.owner, new, None)
        .await
        .unwrap();

    world
        .engine
        .delete_routine(first.id, world.member)
        .await
        .unwrap();
    world.create(daily("evening digest", "18:00")).await;
}

/// Changing only `at` moves `at` and the next run and nothing else.
#[tokio::test]
async fn an_edit_of_the_time_moves_the_next_run_only() {
    let world = world().await;
    let routine = world.create(daily("Evening digest", "18:00")).await;
    let edited = world.edit(routine.id, new_at("6:30")).await.unwrap();
    assert_eq!(edited.at, "06:30");
    runs_next_at(edited.next_fire_at, 6, 30);
    assert_stamp(world.stored_next(routine.id).await);
    let kept = |r: &Routine| {
        (
            r.name.clone(),
            r.prompt.clone(),
            r.every.clone(),
            r.weekday,
            r.created_by,
            r.active,
        )
    };
    assert_eq!(kept(&edited), kept(&routine));
}

/// Changing only the name, even only its case, leaves the next run alone;
/// so does an edit with nothing in it.
#[tokio::test]
async fn an_edit_of_the_name_leaves_the_next_run_alone() {
    let world = world().await;
    let routine = world.create(daily("Evening digest", "18:00")).await;
    let before = world.stored_next(routine.id).await;
    let renamed = world
        .edit(routine.id, new_name(" EVENING Digest "))
        .await
        .unwrap();
    assert_eq!(renamed.name, "EVENING Digest");
    assert_eq!(world.stored_next(routine.id).await, before);

    let same = world
        .edit(routine.id, RoutineEdit::default())
        .await
        .unwrap();
    assert_eq!(
        (same.name.as_str(), same.next_fire_at),
        ("EVENING Digest", renamed.next_fire_at)
    );
    assert_eq!(world.stored_next(routine.id).await, before);
}

/// Daily to weekly needs a weekday; weekly to daily drops it.
#[tokio::test]
async fn changing_how_often_checks_and_clears_the_weekday() {
    let world = world().await;
    let routine = world.create(daily("Evening digest", "18:00")).await;
    let to_weekly = RoutineEdit {
        every: Some("weekly".into()),
        ..RoutineEdit::default()
    };
    assert_eq!(
        refusal(world.edit(routine.id, to_weekly).await),
        "a weekly routine needs its weekday"
    );

    let plan = world.create(weekly("Monday plan", "09:00", "monday")).await;
    let to_daily = RoutineEdit {
        every: Some("daily".into()),
        ..RoutineEdit::default()
    };
    let edited = world.edit(plan.id, to_daily).await.unwrap();
    assert_eq!((edited.every.as_str(), edited.weekday), ("daily", None));
    assert_eq!(
        world
            .engine
            .routine_for(world.member, world.workspace, "Monday plan")
            .await
            .unwrap()
            .weekday,
        None
    );
    runs_next_at(edited.next_fire_at, 9, 0);
}

/// An edit is checked as create is, may not take another routine's name,
/// and a refused edit changes nothing.
#[tokio::test]
async fn an_edit_is_refused_as_create_is() {
    let world = world().await;
    world.create(daily("Evening digest", "18:00")).await;
    let routine = world.create(daily("Morning digest", "07:00")).await;
    assert_eq!(
        refusal(world.edit(routine.id, new_name("  ")).await),
        "a routine needs a name"
    );
    assert_eq!(
        refusal(world.edit(routine.id, new_name("evening DIGEST")).await),
        NAME_TAKEN
    );
    assert_eq!(
        refusal(world.edit(routine.id, new_at("24:00")).await),
        "24:00 is not a time of day; write it as HH:MM, 24-hour, like 18:00"
    );
    let kept = world.named("Morning digest").await.unwrap();
    assert_eq!(kept.at, "07:00");
}

/// A stopped routine whose schedule changes stays stopped, with no next run.
#[tokio::test]
async fn a_stopped_routine_keeps_no_next_run_through_an_edit() {
    let world = world().await;
    let routine = world.create(daily("Evening digest", "18:00")).await;
    world
        .engine
        .stop_routine(routine.id, world.member)
        .await
        .unwrap();
    let edited = world.edit(routine.id, new_at("07:00")).await.unwrap();
    assert_eq!(
        (edited.at.as_str(), edited.active, edited.next_fire_at),
        ("07:00", false, None)
    );
    assert_eq!(world.stored_next(routine.id).await, None);
}

/// Stop clears the next run and can be repeated; start sets it again; start
/// on an active routine leaves its next run as it was.
#[tokio::test]
async fn stop_and_start() {
    let world = world().await;
    let (engine, id, member) = (
        &world.engine,
        world.create(daily("Evening digest", "18:00")).await.id,
        world.member,
    );

    let stopped = engine.stop_routine(id, member).await.unwrap();
    assert_eq!((stopped.active, stopped.next_fire_at), (false, None));
    assert_eq!(world.stored_next(id).await, None);
    assert!(!engine.stop_routine(id, member).await.unwrap().active);

    let started = engine.start_routine(id, member).await.unwrap();
    assert!(started.active);
    runs_next_at(started.next_fire_at, 18, 0);
    assert_stamp(world.stored_next(id).await);

    let planted: DateTime<Utc> = "2030-01-01T18:00:00Z".parse().unwrap();
    RoutineService::new(&engine.db)
        .set_next(id, Some(planted))
        .await
        .unwrap();
    assert_eq!(
        engine.start_routine(id, member).await.unwrap().next_fire_at,
        Some(planted)
    );
    assert_eq!(
        world.stored_next(id).await.as_deref(),
        Some("2030-01-01T18:00:00Z")
    );
}

/// A deleted routine is gone from the list and from every way of naming
/// and changing it, never runs, and the job that made it still finds it.
#[tokio::test]
async fn delete_hides_a_routine_but_its_job_still_finds_it() {
    let world = world().await;
    let job = Uuid::now_v7();
    let new = daily("Evening digest", "18:00");
    let routine = world
        .engine
        .create_routine(world.workspace, world.member, new, Some(job))
        .await
        .unwrap();
    world.create(daily("Morning digest", "07:00")).await;

    let deleted = world
        .engine
        .delete_routine(routine.id, world.member)
        .await
        .unwrap();
    assert!(deleted.deleted() && deleted.deleted_at.is_some());
    assert_eq!((deleted.active, deleted.next_fire_at), (false, None));
    assert_eq!(world.stored_next(routine.id).await, None);

    assert_eq!(world.names().await, ["Morning digest"]);
    assert_eq!(
        refusal(world.named("Evening digest").await),
        "no such routine: Evening digest"
    );
    let id = routine.id.to_string();
    assert_eq!(
        refusal(world.named(&id).await),
        format!("no such routine: {id}")
    );
    for refused in world.every_change(routine.id, world.member).await {
        assert_eq!(refusal(refused), format!("no such routine: {id}"));
    }

    let made = RoutineService::new(&world.engine.db)
        .created_by_job(job)
        .await
        .unwrap();
    assert_eq!(
        made.iter().map(|r| (r.id, r.deleted())).collect::<Vec<_>>(),
        [(routine.id, true)]
    );
}

/// A routine is named by its id or its name in any case, trimmed; an id
/// counts in its own workspace, whichever workspace the caller names.
#[tokio::test]
async fn routine_for_finds_by_id_or_by_name_in_any_case() {
    let world = world().await;
    let routine = world.create(daily("Evening digest", "18:00")).await;
    let elsewhere = world
        .engine
        .create_workspace("Garden club", Some("GC"), None)
        .await
        .unwrap();

    assert_eq!(
        world.named("  evening DIGEST ").await.unwrap().id,
        routine.id
    );
    let by_id = world
        .engine
        .routine_for(world.owner, elsewhere.id, &format!(" {} ", routine.id))
        .await;
    assert_eq!(by_id.unwrap().id, routine.id);
    assert_eq!(
        refusal(world.named(" Night digest ").await),
        "no such routine: Night digest"
    );
}

/// A person outside the workspace learns nothing: by id or by name, and for
/// every change, the answer is `no such routine`, and nothing changes.
#[tokio::test]
async fn a_non_member_is_told_there_is_no_such_routine() {
    let world = world().await;
    let routine = world.create(daily("Evening digest", "18:00")).await;
    let id = routine.id.to_string();
    let missing = format!("no such routine: {id}");
    let (engine, workspace, stranger) = (&world.engine, world.workspace, world.stranger);

    assert_eq!(
        refusal(engine.routine_for(stranger, workspace, &id).await),
        missing
    );
    let by_name = engine
        .routine_for(stranger, workspace, "Evening digest")
        .await;
    assert_eq!(refusal(by_name), "no such routine: Evening digest");
    for refused in world.every_change(routine.id, stranger).await {
        assert_eq!(refusal(refused), missing);
    }
    let kept = world.named(&id).await.unwrap();
    assert!(kept.active && !kept.deleted());
}

/// A workspace starts in UTC. Setting the zone stores its name and moves
/// every active routine's next run into it; a stopped one stays without
/// one; routines made after it run in the new zone.
#[tokio::test]
async fn set_time_zone_moves_the_active_routines() {
    let world = world().await;
    assert_eq!(
        world.engine.time_zone_of(world.workspace).await.unwrap(),
        Tz::UTC
    );
    let active = world.create(daily("Evening digest", "09:00")).await;
    let stopped = world.create(daily("Morning digest", "07:00")).await;
    world
        .engine
        .stop_routine(stopped.id, world.member)
        .await
        .unwrap();

    world
        .engine
        .set_time_zone(world.workspace, world.owner, " Asia/Jakarta ")
        .await
        .unwrap();
    let stored: Option<String> =
        sqlx::query_scalar("select time_zone from workspaces where id = ?")
            .bind(world.workspace)
            .fetch_one(&world.engine.db.pool)
            .await
            .unwrap();
    assert_eq!(stored.as_deref(), Some("Asia/Jakarta"));
    assert_eq!(
        world.engine.time_zone_of(world.workspace).await.unwrap(),
        Tz::Asia__Jakarta
    );

    runs_next_at(
        world.named("Evening digest").await.unwrap().next_fire_at,
        2,
        0,
    );
    assert_stamp(world.stored_next(active.id).await);
    assert_eq!(world.stored_next(stopped.id).await, None);
    runs_next_at(
        world
            .create(daily("Lunch digest", "12:00"))
            .await
            .next_fire_at,
        5,
        0,
    );
}

/// Only an owner sets the zone, and a zone the server does not know is
/// refused; neither refusal changes it.
#[tokio::test]
async fn set_time_zone_is_for_an_owner_and_a_known_zone() {
    let world = world().await;
    let (engine, workspace) = (&world.engine, world.workspace);
    let by_member = engine
        .set_time_zone(workspace, world.member, "Asia/Jakarta")
        .await;
    assert_eq!(
        by_member.unwrap_err().to_string(),
        "only an owner can do that"
    );
    let unknown = engine
        .set_time_zone(workspace, world.owner, " Mars/Olympus_Mons ")
        .await;
    assert_eq!(
        unknown.unwrap_err().to_string(),
        "Mars/Olympus_Mons is not a time zone this server knows; use an IANA name like Asia/Jakarta"
    );
    assert_eq!(engine.time_zone_of(workspace).await.unwrap(), Tz::UTC);
}

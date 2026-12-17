//! One line: queued runs stand by piece of work (milestone date, priority,
//! the piece's place in the line), inside a piece by the sub-task furthest
//! along; once one run waits for room, only light turns start past it.

use super::*;
use crate::services::IssueLinkService;
use sqlx::AssertSqlSafe;

const AT: &str = "2026-12-01T12:00:00+00:00";

/// Three measured runs of each size: a heavy one (the Developer on the
/// repository, 6.0 GB), a mid one (the Tester on no repository, 3.0 GB) and
/// a light one (the Developer on no repository, 0.1 GB).
async fn sizes(world: &World) {
    for n in 100..103 {
        let heavy = task(world, n, true).await;
        let heavy_size = (6_000_000_000, 1.0, 1_000);
        measured(world, heavy, Some(world.repo), world.developer, heavy_size).await;
        let mid = task(world, n + 10, false).await;
        measured(world, mid, None, world.tester, (3_000_000_000, 0.1, 1_000)).await;
        let light = task(world, n + 20, false).await;
        measured(
            world,
            light,
            None,
            world.developer,
            (100_000_000, 0.1, 1_000),
        )
        .await;
    }
}

/// Gives the piece headed by `issue` its place in the line, `minutes` ago.
async fn enter(world: &World, issue: Uuid, minutes: i64) {
    let at = (Utc::now() - Duration::minutes(minutes)).to_rfc3339();
    let mut connection = world.engine.db.pool.acquire().await.unwrap();
    IssueService::enter_line(&mut connection, issue, &at)
        .await
        .unwrap();
}

/// A run of `agent` on `issue`, queued `minutes` ago.
async fn queued_by(world: &World, issue: Uuid, agent: Uuid, minutes: i64) -> Run {
    let run = queued(world, issue, agent).await;
    sqlx::query("update runs set created_at = ? where id = ?")
        .bind(Utc::now() - Duration::minutes(minutes))
        .bind(run.id)
        .execute(&world.engine.db.pool)
        .await
        .unwrap();
    run
}

async fn finish(world: &World, run: Uuid) {
    sqlx::query("update runs set status = 'succeeded', finished_at = ? where id = ?")
        .bind(db::now_rfc3339())
        .bind(run)
        .execute(&world.engine.db.pool)
        .await
        .unwrap();
}

/// A parent with `count` sub-tasks in To do, numbered after it.
async fn piece(world: &World, number: i64, count: i64) -> (Uuid, Vec<Uuid>) {
    let parent = task(world, number, true).await;
    standing(world, parent, "in_progress", "medium", None).await;
    let links = IssueLinkService::new(&world.engine.db);
    let mut subs = Vec::new();
    for n in 1..=count {
        let sub = task(world, number + n, true).await;
        links.place_under(sub, parent, AT).await.unwrap();
        standing(world, sub, "todo", "medium", None).await;
        subs.push(sub);
    }
    (parent, subs)
}

async fn reason_of(world: &World, run: Uuid) -> String {
    let run = RunService::new(&world.engine.db).get(run).await.unwrap();
    run.wait_reason.unwrap_or_default()
}

fn waits_for_memory(reason: &str) -> bool {
    reason.starts_with("Needs ") && reason.contains(" more memory to start")
}

fn behind(reason: &str, key: &str) -> bool {
    reason.starts_with(&format!("Behind {key} in the queue"))
}

fn kept_for(reason: &str, key: &str) -> bool {
    reason.starts_with(&format!("The room left is kept for {key}"))
}

/// An idle runner with 8 GiB: it takes any one run.
fn idle() -> Capacity {
    Capacity {
        idle_memory_bytes: Some(8 * GIB),
        idle_disk_bytes: Some(500 * GIB),
        ..room(8 * GIB, 500 * GIB, 8.0)
    }
}

/// Beside one live run, 3 GiB spare on a runner with 8 GiB idle: a light or
/// a mid run fits, a heavy one does not.
fn beside_a_run() -> Capacity {
    Capacity {
        idle_memory_bytes: Some(8 * GIB),
        idle_disk_bytes: Some(500 * GIB),
        ..beside_one(3 * GIB, 500 * GIB, 8.0)
    }
}

/// Done when 1, with the second piece's runs created first.
#[tokio::test]
async fn every_heavy_run_of_the_first_piece_starts_before_any_of_the_second() {
    let world = world("line-pieces").await;
    sizes(&world).await;
    let (first, a) = piece(&world, 1, 2).await;
    let (second, b) = piece(&world, 4, 2).await;
    enter(&world, first, 20).await;
    enter(&world, second, 10).await;
    let b1 = queued_ago(&world, b[0], 30).await;
    let b2 = queued_ago(&world, b[1], 29).await;
    let a1 = queued_ago(&world, a[0], 2).await;
    let a2 = queued_ago(&world, a[1], 1).await;

    let mut started = Vec::new();
    let one = claimed_with(&world, idle()).await.unwrap();
    started.push(one);
    // Beside it there is no room for a heavy run: the first piece's next run
    // waits for memory and the second piece waits behind it.
    assert_eq!(claimed_with(&world, beside_a_run()).await, None);
    let reason = reason_of(&world, a2.id).await;
    assert!(waits_for_memory(&reason), "{reason}");
    for run in [b1.id, b2.id] {
        let reason = reason_of(&world, run).await;
        assert!(behind(&reason, "KEP-3"), "{reason}");
    }
    for _ in 0..3 {
        finish(&world, *started.last().unwrap()).await;
        started.push(claimed_with(&world, idle()).await.unwrap());
    }
    assert_eq!(started, vec![a1.id, a2.id, b1.id, b2.id]);
}

/// Done when 2: a piece whose only run is going, or whose task is Blocked
/// with nothing queued, holds nothing back.
#[tokio::test]
async fn the_second_piece_starts_when_the_first_has_nothing_queued() {
    let world = world("line-nothing-queued").await;
    sizes(&world).await;
    let first = task(&world, 1, true).await;
    let second = task(&world, 2, true).await;
    enter(&world, first, 20).await;
    enter(&world, second, 10).await;
    let going = queued_ago(&world, first, 5).await;
    assert_eq!(claimed_with(&world, idle()).await, Some(going.id));
    let waiting = queued_ago(&world, second, 1).await;
    let roomy = Capacity {
        idle_memory_bytes: Some(16 * GIB),
        ..beside_one(7 * GIB, 500 * GIB, 8.0)
    };
    assert_eq!(claimed_with(&world, roomy).await, Some(waiting.id));

    let world = self::world("line-blocked").await;
    sizes(&world).await;
    let blocked = task(&world, 1, true).await;
    let second = task(&world, 2, true).await;
    enter(&world, blocked, 20).await;
    enter(&world, second, 10).await;
    standing(&world, blocked, "blocked", "medium", None).await;
    let waiting = queued_ago(&world, second, 1).await;
    assert_eq!(claimed_with(&world, idle()).await, Some(waiting.id));
}

/// Done when 3, with positions and run times set against the order, and a
/// piece entered later whose run in review was queued before all of them.
#[tokio::test]
async fn inside_a_piece_review_goes_before_in_progress_before_to_do() {
    let world = world("line-inside").await;
    let (parent, subs) = piece(&world, 1, 3).await;
    let (todo, in_progress, in_review) = (subs[0], subs[1], subs[2]);
    standing(&world, in_progress, "in_progress", "medium", None).await;
    standing(&world, in_review, "in_review", "medium", None).await;
    let later = task(&world, 5, true).await;
    standing(&world, later, "in_review", "medium", None).await;
    enter(&world, parent, 30).await;
    enter(&world, later, 10).await;
    let later_run = queued_ago(&world, later, 40).await;
    let todo_run = queued_ago(&world, todo, 3).await;
    let in_progress_run = queued_ago(&world, in_progress, 2).await;
    let in_review_run = queued_ago(&world, in_review, 1).await;

    let mut started = Vec::new();
    for _ in 0..4 {
        let run = claimed_with(&world, one_slot()).await.unwrap();
        finish(&world, run).await;
        started.push(run);
    }
    assert_eq!(
        started,
        vec![
            in_review_run.id,
            in_progress_run.id,
            todo_run.id,
            later_run.id
        ]
    );
}

/// Done when 4: the task's turn ends, two later pieces queue runs, and then
/// the task's next agent is owed its turn.
#[tokio::test]
async fn a_tasks_next_turn_keeps_its_place_ahead_of_pieces_queued_earlier() {
    let world = world("line-next-turn").await;
    let first = task(&world, 1, true).await;
    let second = task(&world, 2, true).await;
    let third = task(&world, 3, true).await;
    enter(&world, first, 30).await;
    enter(&world, second, 20).await;
    enter(&world, third, 10).await;
    let turn = queued_by(&world, first, world.developer, 25).await;
    assert_eq!(claimed_with(&world, idle()).await, Some(turn.id));
    let second_run = queued_ago(&world, second, 15).await;
    let third_run = queued_ago(&world, third, 5).await;
    finish(&world, turn.id).await;
    standing(&world, first, "in_progress", "medium", None).await;
    let next = queued_by(&world, first, world.tester, 0).await;

    // No room: the next turn is the one that waits for memory.
    assert_eq!(
        claimed_with(&world, beside_one(GIB, 500 * GIB, 8.0)).await,
        None
    );
    let reason = reason_of(&world, next.id).await;
    assert!(waits_for_memory(&reason), "{reason}");
    for run in [second_run.id, third_run.id] {
        let reason = reason_of(&world, run).await;
        assert!(behind(&reason, "KEP-1"), "{reason}");
    }
    assert_eq!(claimed_with(&world, one_slot()).await, Some(next.id));
}

/// Done when 5: a dated piece goes first, then the higher priority, though
/// it entered later and the earlier piece is in review.
#[tokio::test]
async fn a_higher_priority_piece_entered_later_goes_ahead_of_a_lower_one_entered_earlier() {
    let world = world("line-priority").await;
    let medium = task(&world, 1, true).await;
    let high = task(&world, 2, true).await;
    let dated = task(&world, 3, true).await;
    standing(&world, medium, "in_review", "medium", None).await;
    standing(&world, high, "todo", "high", None).await;
    standing(&world, dated, "todo", "low", Some("2026-03-01")).await;
    enter(&world, medium, 30).await;
    enter(&world, high, 10).await;
    enter(&world, dated, 1).await;
    let medium_run = queued_ago(&world, medium, 20).await;
    let high_run = queued_ago(&world, high, 5).await;
    let dated_run = queued_ago(&world, dated, 1).await;

    let mut started = Vec::new();
    for _ in 0..3 {
        let run = claimed_with(&world, one_slot()).await.unwrap();
        finish(&world, run).await;
        started.push(run);
    }
    assert_eq!(started, vec![dated_run.id, high_run.id, medium_run.id]);
}

/// The piece's place as stored on `issue`.
async fn place_of(world: &World, issue: Uuid) -> Option<String> {
    sqlx::query_scalar("select line_entered_at from issues where id = ?")
        .bind(issue)
        .fetch_one(&world.engine.db.pool)
        .await
        .unwrap()
}

/// A stored place as an instant, so places compare by time and not text.
fn instant(place: &Option<String>) -> DateTime<Utc> {
    let place = place.as_deref().expect("a place");
    DateTime::parse_from_rfc3339(place)
        .unwrap()
        .with_timezone(&Utc)
}

async fn set_status(world: &World, issue: Uuid, status: &str) {
    IssueService::new(&world.engine.db)
        .set_status(issue, status, None, &db::now_rfc3339())
        .await
        .unwrap();
}

/// Done when 6, through the engine's own run creation.
#[tokio::test]
async fn the_place_is_written_by_the_first_run_on_the_head_kept_and_cleared_by_backlog() {
    let world = world("line-place").await;
    let alone = task(&world, 1, true).await;
    assert_eq!(place_of(&world, alone).await, None);
    let first = queued(&world, alone, world.developer).await;
    let place = place_of(&world, alone).await;
    assert!(place.is_some(), "the first run writes the place");
    finish(&world, first.id).await;
    time::sleep(StdDuration::from_millis(5)).await;
    let second = queued(&world, alone, world.tester).await;
    assert_eq!(place_of(&world, alone).await, place, "a later run keeps it");
    finish(&world, second.id).await;

    for (away, back) in [("blocked", "in_progress"), ("in_review", "in_progress")] {
        set_status(&world, alone, away).await;
        set_status(&world, alone, back).await;
        assert_eq!(place_of(&world, alone).await, place, "{away} keeps it");
    }
    set_status(&world, alone, "backlog").await;
    assert_eq!(place_of(&world, alone).await, None, "Backlog clears it");
    set_status(&world, alone, "in_progress").await;
    time::sleep(StdDuration::from_millis(5)).await;
    queued(&world, alone, world.developer).await;
    let again = place_of(&world, alone).await;
    assert!(
        instant(&again) > instant(&place),
        "{again:?} after {place:?}"
    );

    // A sub-task's run writes the parent's place, not its own; moving the
    // sub-task to Backlog leaves the parent's place alone.
    let (parent, subs) = piece(&world, 10, 1).await;
    queued(&world, subs[0], world.developer).await;
    let parent_place = place_of(&world, parent).await;
    assert!(parent_place.is_some(), "the parent holds the piece's place");
    assert_eq!(place_of(&world, subs[0]).await, None);
    set_status(&world, subs[0], "backlog").await;
    assert_eq!(place_of(&world, parent).await, parent_place);
}

/// The backfill statement of the migration that adds the place.
fn backfill_sql() -> String {
    let path = format!(
        "{}/migrations/0086_line_entered_at.sql",
        env!("CARGO_MANIFEST_DIR")
    );
    let sql = fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"));
    let start = sql
        .find("update issues")
        .unwrap_or_else(|| panic!("{path} has no backfill `update issues`"));
    sql[start..].to_string()
}

/// A finished run on `issue` created at `at`, as rows written before the
/// place existed.
async fn old_run(world: &World, issue: Uuid, at: &str) {
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,?,1,'main','prompt','/tmp','succeeded','model-x',?)")
        .bind(Uuid::now_v7()).bind(issue).bind(world.repo).bind(world.developer).bind(at)
        .execute(&world.engine.db.pool).await.unwrap();
}

/// Done when 6, the backfill. This test is about migrating: it runs the
/// migration's statement on rows written without a place.
#[tokio::test]
async fn the_migration_gives_each_piece_its_earliest_run_as_its_place() {
    let world = world("line-backfill").await;
    let alone = task(&world, 1, true).await;
    old_run(&world, alone, "2026-01-02T11:00:00+00:00").await;
    old_run(&world, alone, "2026-01-02T10:00:00+00:00").await;
    let (parent, subs) = piece(&world, 2, 1).await;
    old_run(&world, parent, "2026-01-03T12:00:00+00:00").await;
    old_run(&world, subs[0], "2026-01-03T09:00:00+00:00").await;
    let shelved = task(&world, 4, true).await;
    standing(&world, shelved, "backlog", "medium", None).await;
    old_run(&world, shelved, "2026-01-01T09:00:00+00:00").await;
    let fresh = task(&world, 5, true).await;

    sqlx::query(AssertSqlSafe(backfill_sql()))
        .execute(&world.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(
        place_of(&world, alone).await.as_deref(),
        Some("2026-01-02T10:00:00+00:00")
    );
    assert_eq!(
        place_of(&world, parent).await.as_deref(),
        Some("2026-01-03T09:00:00+00:00"),
        "a parent's place is the earliest run of its piece"
    );
    assert_eq!(place_of(&world, subs[0]).await, None);
    assert_eq!(
        place_of(&world, shelved).await,
        None,
        "Backlog has no place"
    );
    assert_eq!(place_of(&world, fresh).await, None, "no run, no place");
}

/// Four pieces queued in this order a moment ago: a heavy run, a second
/// heavy run, a mid run (3.0 GB, which fits beside a run) and a light one.
async fn heavy_mid_light(world: &World) -> [Run; 4] {
    sizes(world).await;
    let issues = [
        task(world, 1, true).await,
        task(world, 2, true).await,
        task(world, 3, false).await,
        task(world, 4, false).await,
    ];
    for (issue, minutes) in issues.iter().zip([4, 3, 2, 1]) {
        enter(world, *issue, minutes).await;
    }
    [
        queued_by(world, issues[0], world.developer, 0).await,
        queued_by(world, issues[1], world.developer, 0).await,
        queued_by(world, issues[2], world.tester, 0).await,
        queued_by(world, issues[3], world.developer, 0).await,
    ]
}

/// Done when 7: the heavy run was refused a moment ago, in this very
/// claim, and still holds the line; the light turn passes it within the
/// cap, the mid run does not.
#[tokio::test]
async fn a_light_turn_starts_past_a_heavy_run_refused_a_moment_ago() {
    let world = world("line-light").await;
    let [waiting, heavy, mid, light] = heavy_mid_light(&world).await;
    assert_eq!(claimed_with(&world, beside_a_run()).await, Some(light.id));
    let reason = reason_of(&world, waiting.id).await;
    assert!(waits_for_memory(&reason), "{reason}");
    for run in [heavy.id, mid.id] {
        let reason = reason_of(&world, run).await;
        assert!(behind(&reason, "KEP-1"), "{reason}");
    }

    // No light turn fits beside the waiting run on an idle runner: the
    // light turn is kept back too.
    let world = self::world("line-light-cap").await;
    let [waiting, _, _, light] = heavy_mid_light(&world).await;
    let needs = world.engine.predict_need(&waiting).await.unwrap();
    let no_cap = Capacity {
        idle_memory_bytes: Some(needs.memory_bytes + GIB / 2),
        ..beside_a_run()
    };
    assert_eq!(claimed_with(&world, no_cap).await, None);
    let reason = reason_of(&world, light.id).await;
    assert!(kept_for(&reason, "KEP-1"), "{reason}");
}

/// Done when 8: with a run held for room, every other queued run says
/// which of the three reasons holds it, and that reason is true of it.
#[tokio::test]
async fn every_waiting_run_says_a_reason_that_is_true_for_it() {
    let world = world("line-reasons").await;
    let [waiting, heavy, mid, light] = heavy_mid_light(&world).await;
    let needs = world.engine.predict_need(&waiting).await.unwrap();
    let no_cap = Capacity {
        idle_memory_bytes: Some(needs.memory_bytes + GIB / 2),
        ..beside_a_run()
    };
    assert_eq!(claimed_with(&world, no_cap).await, None);
    let said = [
        reason_of(&world, waiting.id).await,
        reason_of(&world, heavy.id).await,
        reason_of(&world, mid.id).await,
        reason_of(&world, light.id).await,
    ];
    assert!(waits_for_memory(&said[0]), "{said:?}");
    assert!(behind(&said[1], "KEP-1"), "{said:?}");
    assert!(behind(&said[2], "KEP-1"), "{said:?}");
    assert!(kept_for(&said[3], "KEP-1"), "{said:?}");
    // The mid run would fit the room left: its reason is the line, not
    // memory it lacks.
    assert!(!waits_for_memory(&said[2]), "{said:?}");
}

/// A run that needs more than the runner has when idle holds the line at
/// once: a heavy run waits behind it, a light turn is kept back, and it
/// starts when the runner has drained.
#[tokio::test]
async fn a_run_that_fits_no_idle_runner_holds_the_line_until_the_runner_drains() {
    let world = world("line-drain").await;
    let [waiting, heavy, _, light] = heavy_mid_light(&world).await;
    let small = Capacity {
        idle_memory_bytes: Some(4 * GIB),
        ..beside_a_run()
    };
    assert_eq!(claimed_with(&world, small).await, None);
    let reason = reason_of(&world, waiting.id).await;
    assert!(waits_for_memory(&reason), "{reason}");
    let reason = reason_of(&world, heavy.id).await;
    assert!(behind(&reason, "KEP-1"), "{reason}");
    let reason = reason_of(&world, light.id).await;
    assert!(kept_for(&reason, "KEP-1"), "{reason}");

    let drained = Capacity {
        idle_memory_bytes: Some(4 * GIB),
        idle_disk_bytes: Some(500 * GIB),
        ..room(4 * GIB, 500 * GIB, 8.0)
    };
    assert_eq!(claimed_with(&world, drained).await, Some(waiting.id));
}

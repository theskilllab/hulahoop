//! The wait after an accepted re-run: GitHub drops the failed check from its
//! list before the queued one arrives, so a sync in that gap sees only
//! successes. While the server remembers the workflow runs it asked to run
//! again, such a reading is stored as `RUNNING`.
//!
//! A test builds the gap itself: the fake's re-run route changes nothing, so
//! the test moves the checks and the workflow run as GitHub would.

use super::fake_upkeep::{workflow_run, Refusal};
use super::upkeep::{linked, rerun, row, set_ci, FAILED_RUN, HEAD};
use super::*;
use crate::github::WorkflowRun;
use crate::pulls::rerun_wait::{seen, stays, Seen};
use chrono::Duration as Span;

/// The check runs on [`HEAD`]: `Some(conclusion)` is a completed check,
/// `None` one still running.
fn set_checks(world: &World, checks: &[Option<&str>]) {
    let listed = checks
        .iter()
        .enumerate()
        .map(|(i, conclusion)| match conclusion {
            Some(done) => {
                json!({ "name": format!("check {i}"), "status": "completed", "conclusion": done })
            }
            None => json!({ "name": format!("check {i}"), "status": "queued", "conclusion": null }),
        })
        .collect();
    world
        .fake
        .lock()
        .unwrap()
        .checks
        .insert(HEAD.into(), listed);
}

/// The failed workflow run as GitHub now reads it.
fn set_run(world: &World, status: &str, conclusion: Option<&str>, attempt: i64) {
    let mut run = workflow_run(FAILED_RUN, HEAD, status, conclusion);
    run["run_attempt"] = json!(attempt);
    world
        .fake
        .lock()
        .unwrap()
        .upkeep
        .workflow_runs
        .insert(HEAD.into(), vec![run]);
}

/// Failing CI, a re-run GitHub accepted, and the gap: the failed check has
/// left the list, the others are green, and the run still reads completed
/// on its first attempt.
async fn in_the_gap() -> (World, Uuid) {
    let (world, issue) = linked("failure").await;
    rerun(&world).await.unwrap();
    assert_eq!(world.fake.lock().unwrap().upkeep.reruns, vec![FAILED_RUN]);
    set_checks(&world, &[Some("success")]);
    set_run(&world, "completed", Some("failure"), 1);
    (world, issue)
}

async fn sync(world: &World, issue: Uuid) -> Value {
    world.engine.sync_pull_requests(None).await.unwrap();
    row(world, issue).await
}

async fn remembered(world: &World) -> i64 {
    sqlx::query_scalar("select count(*) from pull_request_reruns")
        .fetch_one(&world.engine.db.pool)
        .await
        .unwrap()
}

/// Moves every remembered re-run `seconds` into the past.
async fn age(world: &World, seconds: i64) {
    let asked = (Utc::now() - Span::seconds(seconds)).to_rfc3339();
    sqlx::query("update pull_request_reruns set asked_at = ?")
        .bind(asked)
        .execute(&world.engine.db.pool)
        .await
        .unwrap();
}

fn run_reads(world: &World) -> usize {
    world.fake.lock().unwrap().upkeep.run_reads
}

/// Done when 1 (T1).
#[tokio::test]
async fn a_sync_in_the_gap_after_a_rerun_stays_running_and_merge_is_refused() {
    let (world, issue) = in_the_gap().await;
    assert_eq!(
        remembered(&world).await,
        1,
        "the accepted run is remembered"
    );

    let after = sync(&world, issue).await;
    assert_eq!(after["ciState"], "RUNNING");
    assert_eq!(after["canRerunChecks"], false);

    world.approve(1);
    let refused = merge_refusal(&world, MergeMethod::Squash, None).await;
    assert_eq!(refused, "CI is still running");
    assert!(world.fake.lock().unwrap().merges.is_empty());
    assert_eq!(row(&world, issue).await["ciState"], "RUNNING");
}

/// T1b: when the failed check was the only one, the gap is an empty list,
/// which reads `NONE` and would let a merge through.
#[tokio::test]
async fn an_empty_checks_list_in_the_gap_stays_running() {
    let (world, issue) = in_the_gap().await;
    set_checks(&world, &[]);
    assert_eq!(sync(&world, issue).await["ciState"], "RUNNING");
}

/// Done when 2 (T2), ending green and ending red.
#[tokio::test]
async fn once_the_rerun_shows_the_checks_list_alone_decides() {
    for (ends, state) in [("success", "PASSING"), ("failure", "FAILING")] {
        let (world, issue) = in_the_gap().await;
        set_run(&world, "queued", None, 2);
        set_checks(&world, &[Some("success"), None]);
        assert_eq!(sync(&world, issue).await["ciState"], "RUNNING", "{ends}");
        assert_eq!(remembered(&world).await, 0, "{ends}: the run has shown");

        set_run(&world, "completed", Some(ends), 2);
        set_checks(&world, &[Some("success"), Some(ends)]);
        let reads = run_reads(&world);
        assert_eq!(sync(&world, issue).await["ciState"], state, "{ends}");
        assert_eq!(run_reads(&world), reads, "{ends}: nothing left to ask");
    }
}

/// T2b: the run has started but its check is not in the list yet; that is
/// still the gap.
#[tokio::test]
async fn a_started_run_whose_check_is_not_listed_yet_still_holds() {
    let (world, issue) = in_the_gap().await;
    set_run(&world, "in_progress", None, 2);
    assert_eq!(sync(&world, issue).await["ciState"], "RUNNING");
    assert_eq!(remembered(&world).await, 1);
}

/// T2c: a run finished on a later attempt is over.
#[tokio::test]
async fn a_run_finished_on_a_later_attempt_ends_the_wait() {
    let (world, issue) = in_the_gap().await;
    set_run(&world, "completed", Some("success"), 2);
    assert_eq!(sync(&world, issue).await["ciState"], "PASSING");
    assert_eq!(remembered(&world).await, 0);
}

/// Done when 3 (T3): only `PASSING` is held back; the run not shown yet is
/// still remembered.
#[tokio::test]
async fn a_failing_reading_during_the_wait_is_stored_as_failing() {
    let (world, issue) = in_the_gap().await;
    set_checks(&world, &[Some("success"), Some("failure")]);
    let after = sync(&world, issue).await;
    assert_eq!(after["ciState"], "FAILING");
    assert_eq!(after["canRerunChecks"], true);
    assert_eq!(remembered(&world).await, 1);
}

/// Done when 4 (T4).
#[tokio::test]
async fn a_new_head_drops_the_wait_without_asking_github() {
    let (world, issue) = in_the_gap().await;
    {
        let mut fake = world.fake.lock().unwrap();
        fake.pulls[0]["head"]["sha"] = json!("sha2");
        fake.pulls[0]["updated_at"] = json!((Utc::now() + Span::seconds(5)).to_rfc3339());
        fake.upkeep.behind.insert("sha2".into(), 0);
        fake.checks.insert(
            "sha2".into(),
            vec![json!({ "name": "ci", "status": "completed", "conclusion": "success" })],
        );
    }
    let reads = run_reads(&world);
    let after = sync(&world, issue).await;
    assert_eq!(after["headSha"], "sha2");
    assert_eq!(after["ciState"], "PASSING");
    assert_eq!(remembered(&world).await, 0);
    assert_eq!(
        run_reads(&world),
        reads,
        "the old head's runs are not asked"
    );
}

/// Done when 5 (T5): 120 seconds from the press, by the clock.
#[tokio::test]
async fn the_wait_ends_after_120_seconds_when_github_never_shows_the_rerun() {
    let (world, issue) = in_the_gap().await;
    age(&world, 60).await;
    assert_eq!(sync(&world, issue).await["ciState"], "RUNNING");
    assert_eq!(remembered(&world).await, 1);

    age(&world, 121).await;
    assert_eq!(sync(&world, issue).await["ciState"], "PASSING");
    assert_eq!(remembered(&world).await, 0);
}

/// T7: a run that cannot be read (the App may not read Actions) holds on the
/// clock alone.
#[tokio::test]
async fn a_refused_run_read_holds_until_the_clock_ends_it() {
    let (world, issue) = in_the_gap().await;
    world.fake.lock().unwrap().upkeep.run_read_refusal =
        Some(Refusal::new(403, "Resource not accessible by integration"));
    assert_eq!(sync(&world, issue).await["ciState"], "RUNNING");
    age(&world, 121).await;
    assert_eq!(sync(&world, issue).await["ciState"], "PASSING");
}

/// Done when 6 (T6): no re-run was asked, so neither a sync nor the detail
/// view asks GitHub about workflow runs.
#[tokio::test]
async fn a_pull_request_never_rerun_costs_no_request_about_workflow_runs() {
    let (world, issue) = linked("in_progress").await;
    set_ci(&world, "success");
    assert_eq!(sync(&world, issue).await["ciState"], "PASSING");
    world
        .engine
        .pull_request_detail(world.repo, 1)
        .await
        .unwrap()
        .unwrap();
    let fake = world.fake.lock().unwrap();
    assert_eq!(fake.upkeep.run_reads, 0);
    assert_eq!(fake.upkeep.run_listings, 0);
}

/// T8: what is remembered is in the database, so an engine opened again on
/// it still holds.
#[tokio::test]
async fn the_wait_survives_a_restart() {
    let (world, issue) = in_the_gap().await;
    let mut again = Engine::new(Db::open(&world.directory).await.unwrap());
    again.github_api = world.engine.github_api.clone();
    again.sync_pull_requests(None).await.unwrap();
    assert_eq!(row(&world, issue).await["ciState"], "RUNNING");
}

/// D2: what a read of the run means for the attempt that failed.
#[test]
fn a_read_run_is_started_finished_or_not_shown() {
    let run = |attempt, completed| WorkflowRun { attempt, completed };
    assert_eq!(seen(1, Some(&run(2, false))), Seen::Started);
    assert_eq!(seen(1, Some(&run(1, false))), Seen::Started);
    assert_eq!(seen(1, Some(&run(2, true))), Seen::Finished);
    assert_eq!(seen(1, Some(&run(1, true))), Seen::NotShown);
    assert_eq!(seen(1, None), Seen::NotShown);
}

/// D3 step 4 and D4: which rows stay after a reading.
#[test]
fn a_row_stays_only_while_the_rerun_has_not_shown_within_the_bound() {
    let now = Utc::now();
    let fresh = now - Span::seconds(10);
    assert!(stays(Seen::NotShown, CiState::Passing, fresh, now));
    assert!(stays(Seen::NotShown, CiState::Failing, fresh, now));
    assert!(stays(Seen::Started, CiState::Passing, fresh, now));
    assert!(stays(Seen::Started, CiState::None, fresh, now));
    assert!(!stays(Seen::Started, CiState::Running, fresh, now));
    assert!(!stays(Seen::Started, CiState::Failing, fresh, now));
    assert!(!stays(Seen::Finished, CiState::Passing, fresh, now));
    let old = now - Span::seconds(120);
    assert!(!stays(Seen::NotShown, CiState::Passing, old, now));
    assert!(!stays(Seen::Started, CiState::Passing, old, now));
}

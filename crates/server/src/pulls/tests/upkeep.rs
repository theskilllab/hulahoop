//! Re-run failed checks and Update from the base branch, through GraphQL as
//! the app calls them: each is the person's own act on GitHub first, writes
//! the cached row at once and leaves the task as it was.

use super::fake_upkeep::{updated, workflow_run, Refusal};
use super::*;
use crate::gql::testing::schema_as_owner;
use chrono::Duration as Span;
use sqlx::AssertSqlSafe;

mod rules;

pub(super) const HEAD: &str = "sha1";
/// The run of GitHub Actions that failed on [`HEAD`].
pub(super) const FAILED_RUN: i64 = 11;
const ROW: &str =
    "number state merged headSha ciState behindBy canRerunChecks canUpdateBranch upkeepBlockedReason";
const PERMISSION: &str = "Your GitHub token may not re-run checks in acme/widgets. A fine-grained token needs the repository permission \"Actions: Read and write\"; a classic token needs the \"repo\" scope. Change the token on GitHub, then press again. GitHub said: ";
const CONFLICT: &str = " Resolving a conflict is an agent's job: request changes on the task.";

/// CI on the head as `ci` says (`failure`, `success` or `in_progress`), from
/// one check run and the Actions run behind it.
pub(super) fn set_ci(world: &World, ci: &str) {
    let (status, conclusion) = match ci {
        "in_progress" => ("in_progress", None),
        done => ("completed", Some(done)),
    };
    let mut fake = world.fake.lock().unwrap();
    fake.checks.insert(
        HEAD.into(),
        vec![json!({ "name": "ci", "status": status, "conclusion": conclusion })],
    );
    fake.upkeep.workflow_runs.insert(
        HEAD.into(),
        vec![workflow_run(FAILED_RUN, HEAD, status, conclusion)],
    );
}

/// Open #1 by the agent, linked to WID-1 in review, three commits behind
/// main, with CI as `ci` says; synced with a token.
pub(super) async fn linked(ci: &str) -> (World, Uuid) {
    let world = world().await;
    {
        let mut fake = world.fake.lock().unwrap();
        fake.pulls = vec![pull_json(1, "hulahoop-dev[bot]", HEAD)];
        fake.upkeep.behind.insert(HEAD.into(), 3);
    }
    set_ci(&world, ci);
    let issue = world.task("in_review", 1).await;
    world.engine.set_github_token(GOOD).await.unwrap();
    world.engine.sync_pull_requests(None).await.unwrap();
    (world, issue)
}

async fn execute(world: &World, query: &str) -> Result<Value, String> {
    let schema = schema_as_owner(world.engine.clone()).await;
    let response = schema.execute(query).await;
    if let Some(error) = response.errors.first() {
        return Err(error.message.clone());
    }
    Ok(response.data.into_json().unwrap())
}

/// The task's cached pull request row, as `Issue.pullRequest` reads it.
pub(super) async fn row(world: &World, issue: Uuid) -> Value {
    let data = execute(
        world,
        &format!("{{ issue(id: \"{issue}\") {{ pullRequest {{ {ROW} }} }} }}"),
    )
    .await
    .unwrap();
    data["issue"]["pullRequest"].clone()
}

pub(super) async fn rerun(world: &World) -> Result<Value, String> {
    let repo = world.repo;
    execute(
        world,
        &format!("mutation {{ rerunFailedChecks(repoId: \"{repo}\", number: 1) {{ {ROW} }} }}"),
    )
    .await
    .map(|data| data["rerunFailedChecks"].clone())
}

async fn update(world: &World) -> Result<Value, String> {
    let repo = world.repo;
    execute(
        world,
        &format!(
            "mutation {{ updatePullRequestBranch(repoId: \"{repo}\", number: 1) {{ {ROW} }} }}"
        ),
    )
    .await
    .map(|data| data["updatePullRequestBranch"].clone())
}

/// What either action must leave alone: the task's status, its runs and its
/// comments.
#[derive(Debug, PartialEq)]
struct TaskState {
    status: String,
    runs: i64,
    comments: i64,
}

async fn task_state(world: &World, issue: Uuid) -> TaskState {
    let count = |table: &'static str| {
        let pool = world.engine.db.pool.clone();
        async move {
            sqlx::query_scalar::<_, i64>(AssertSqlSafe(format!(
                "select count(*) from {table} where issue_id = ?"
            )))
            .bind(issue)
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };
    TaskState {
        status: world.status_of(issue).await,
        runs: count("runs").await,
        comments: count("comments").await,
    }
}

/// Done when 1, and the compare call made when the conflict check is due.
#[tokio::test]
async fn failed_ci_offers_a_rerun_that_asks_github_once_and_reads_running() {
    let (world, issue) = linked("failure").await;
    let before = row(&world, issue).await;
    assert_eq!(before["ciState"], "FAILING");
    assert_eq!(before["behindBy"], 3, "the sync read the compare call");
    assert_eq!(before["canRerunChecks"], true);
    assert_eq!(before["upkeepBlockedReason"], Value::Null);
    let task = task_state(&world, issue).await;

    let returned = rerun(&world).await.unwrap();
    assert_eq!(returned["ciState"], "RUNNING");
    assert_eq!(world.fake.lock().unwrap().upkeep.reruns, vec![FAILED_RUN]);
    let after = row(&world, issue).await;
    assert_eq!(after["ciState"], "RUNNING");
    assert_eq!(after["canRerunChecks"], false);
    assert_eq!(task_state(&world, issue).await, task, "Done when 6");
}

#[tokio::test]
async fn only_the_completed_runs_that_failed_are_run_again_in_order() {
    let (world, _) = linked("failure").await;
    world.fake.lock().unwrap().upkeep.workflow_runs.insert(
        HEAD.into(),
        vec![
            workflow_run(11, HEAD, "completed", Some("failure")),
            workflow_run(12, HEAD, "completed", Some("success")),
            workflow_run(13, HEAD, "completed", Some("cancelled")),
            workflow_run(14, HEAD, "in_progress", None),
            workflow_run(15, HEAD, "completed", Some("timed_out")),
            workflow_run(16, HEAD, "completed", Some("startup_failure")),
            workflow_run(17, HEAD, "completed", Some("skipped")),
        ],
    );
    rerun(&world).await.unwrap();
    assert_eq!(
        world.fake.lock().unwrap().upkeep.reruns,
        vec![11, 13, 15, 16]
    );
}

/// Done when 3: no re-run while CI is green or running, offered or pressed.
#[tokio::test]
async fn a_rerun_is_refused_while_ci_is_green_or_running_and_posts_nothing() {
    for (ci, refusal) in [
        ("success", "CI is not failing on #1"),
        ("in_progress", "CI is still running on #1"),
    ] {
        let (world, issue) = linked(ci).await;
        assert_eq!(row(&world, issue).await["canRerunChecks"], false, "{ci}");
        assert_eq!(rerun(&world).await.unwrap_err(), refusal, "{ci}");
        assert!(world.fake.lock().unwrap().upkeep.reruns.is_empty(), "{ci}");
    }
}

#[tokio::test]
async fn checks_github_actions_did_not_run_are_not_run_again() {
    let (world, issue) = linked("failure").await;
    world.fake.lock().unwrap().upkeep.workflow_runs.clear();
    assert_eq!(
        rerun(&world).await.unwrap_err(),
        "The failing checks on #1 were not run by GitHub Actions, so GitHub cannot run them again from here."
    );
    assert!(world.fake.lock().unwrap().upkeep.reruns.is_empty());
    assert_eq!(row(&world, issue).await["ciState"], "FAILING");
}

/// Done when 4: a 403 or a 404 on the re-run, or on the listing, is the
/// permission sentence with GitHub's own words; nothing moves.
#[tokio::test]
async fn a_403_or_404_on_rerun_gives_the_permission_sentence_and_leaves_all_alone() {
    let said = "Resource not accessible by personal access token";
    for status in [403, 404] {
        let (world, issue) = linked("failure").await;
        let task = task_state(&world, issue).await;
        world
            .fake
            .lock()
            .unwrap()
            .upkeep
            .rerun_refusals
            .insert(FAILED_RUN, Refusal::new(status, said));
        assert_eq!(
            rerun(&world).await.unwrap_err(),
            format!("{PERMISSION}{said}"),
            "{status}"
        );
        assert_eq!(row(&world, issue).await["ciState"], "FAILING", "{status}");
        assert_eq!(task_state(&world, issue).await, task, "{status}");
    }

    let (world, _) = linked("failure").await;
    world.fake.lock().unwrap().upkeep.listing_refusal = Some(Refusal::new(403, said));
    assert_eq!(
        rerun(&world).await.unwrap_err(),
        format!("{PERMISSION}{said}"),
        "a refused listing"
    );
}

/// Decision 2: a rate limit is not a missing permission.
#[tokio::test]
async fn a_rate_limited_403_keeps_its_own_text() {
    let (world, issue) = linked("failure").await;
    world.fake.lock().unwrap().upkeep.rerun_refusals.insert(
        FAILED_RUN,
        Refusal::rate_limited(403, "API rate limit exceeded"),
    );
    let refused = rerun(&world).await.unwrap_err();
    assert!(!refused.contains("may not re-run checks"), "{refused}");
    assert!(refused.contains("API rate limit exceeded"), "{refused}");
    assert_eq!(row(&world, issue).await["ciState"], "FAILING");
}

#[tokio::test]
async fn another_refusal_of_a_rerun_carries_githubs_reason() {
    let (world, issue) = linked("failure").await;
    let task = task_state(&world, issue).await;
    world.fake.lock().unwrap().upkeep.rerun_refusals.insert(
        FAILED_RUN,
        Refusal::new(422, "This workflow run cannot be rerun"),
    );
    assert_eq!(
        rerun(&world).await.unwrap_err(),
        "GitHub refused to re-run the checks on #1: This workflow run cannot be rerun"
    );
    assert_eq!(row(&world, issue).await["ciState"], "FAILING");
    assert_eq!(task_state(&world, issue).await, task);
}

/// One run accepted and the next refused: CI is running again, and the
/// refusal still reaches the person.
#[tokio::test]
async fn a_rerun_refused_after_one_was_accepted_still_marks_ci_running() {
    let (world, issue) = linked("failure").await;
    {
        let mut fake = world.fake.lock().unwrap();
        fake.upkeep.workflow_runs.insert(
            HEAD.into(),
            vec![
                workflow_run(11, HEAD, "completed", Some("failure")),
                workflow_run(12, HEAD, "completed", Some("failure")),
                workflow_run(13, HEAD, "completed", Some("failure")),
            ],
        );
        fake.upkeep
            .rerun_refusals
            .insert(12, Refusal::new(422, "This workflow run cannot be rerun"));
    }
    let refused = rerun(&world).await.unwrap_err();
    assert!(refused.contains("cannot be rerun"), "{refused}");
    assert_eq!(
        world.fake.lock().unwrap().upkeep.reruns,
        vec![11],
        "stops at the first refusal"
    );
    assert_eq!(row(&world, issue).await["ciState"], "RUNNING");
}

/// Done when 2: the branch is updated pinned to the head the person saw, and
/// the row has the new head and is no longer behind.
#[tokio::test]
async fn a_branch_behind_its_base_is_updated_and_the_row_has_the_new_head() {
    let (world, issue) = linked("success").await;
    let before = row(&world, issue).await;
    assert_eq!(before["canUpdateBranch"], true);
    let task = task_state(&world, issue).await;

    let returned = update(&world).await.unwrap();
    assert_eq!(returned["headSha"], updated(HEAD));
    assert_eq!(returned["behindBy"], 0);
    {
        let fake = world.fake.lock().unwrap();
        assert_eq!(fake.upkeep.updates.len(), 1);
        assert_eq!(fake.upkeep.updates[0].1["expected_head_sha"], HEAD);
    }
    let after = row(&world, issue).await;
    assert_eq!(after["headSha"], updated(HEAD));
    assert_eq!(after["behindBy"], 0);
    assert_eq!(after["canUpdateBranch"], false);
    assert_eq!(task_state(&world, issue).await, task, "Done when 6");
}

/// Done when 4 for an update, with the conflict sentence when GitHub's
/// conflict check says the branch conflicts.
#[tokio::test]
async fn a_refused_update_leaves_row_and_task_and_carries_githubs_reason() {
    let said = "merge conflict between base and head";
    for conflicting in [false, true] {
        let (world, issue) = linked("success").await;
        {
            let mut fake = world.fake.lock().unwrap();
            fake.pulls[0]["mergeable"] = json!(!conflicting);
            fake.upkeep.update_refusal = Some(Refusal::new(422, said));
        }
        let task = task_state(&world, issue).await;
        let expected = format!(
            "GitHub refused to update #1 from main: {said}{}",
            if conflicting { CONFLICT } else { "" }
        );
        assert_eq!(update(&world).await.unwrap_err(), expected);
        let after = row(&world, issue).await;
        assert_eq!(after["headSha"], HEAD, "{conflicting}");
        assert_eq!(after["behindBy"], 3, "{conflicting}");
        assert_eq!(
            after["canUpdateBranch"], true,
            "a conflicting branch is still offered"
        );
        assert_eq!(task_state(&world, issue).await, task, "{conflicting}");
    }
}

#[tokio::test]
async fn an_up_to_date_branch_is_neither_offered_nor_updated() {
    let (world, issue) = linked("success").await;
    world
        .fake
        .lock()
        .unwrap()
        .upkeep
        .behind
        .insert(HEAD.into(), 0);
    world.engine.sync_pull_requests(None).await.unwrap();
    // The sync may not ask again; the press does, through the fresh read.
    assert_eq!(
        update(&world).await.unwrap_err(),
        "#1 is already up to date with main"
    );
    assert_eq!(world.fake.lock().unwrap().upkeep.update_asks, 0);
    let after = row(&world, issue).await;
    assert_eq!(after["behindBy"], 0);
    assert_eq!(after["canUpdateBranch"], false);
}

async fn set_run(world: &World, run: Uuid, status: &str, head: Option<&str>) {
    sqlx::query("update runs set status = ?, head_bookmark = ? where id = ?")
        .bind(status)
        .bind(head)
        .bind(run)
        .execute(&world.engine.db.pool)
        .await
        .unwrap();
}

async fn open_pr_job(world: &World, issue: Uuid, status: &str, run: Uuid) {
    sqlx::query("insert into runner_jobs (id, repo_id, issue_id, kind, payload, status, created_at) values (?,?,?,'open_pr',?,?,?)")
        .bind(Uuid::now_v7())
        .bind(world.repo)
        .bind(issue)
        .bind(json!({ "run_id": run }).to_string())
        .bind(status)
        .bind(db::now_rfc3339())
        .execute(&world.engine.db.pool)
        .await
        .unwrap();
}

/// Done when 5: a live run, a pending push and a head not pushed yet each
/// refuse the update before GitHub is asked.
#[tokio::test]
async fn an_update_is_refused_while_the_task_has_work_not_on_github() {
    let unpushed =
        "WID-1 has work that is not on the pull request yet; update the branch after it is pushed";
    let (world, issue) = linked("success").await;
    let run = world.run(issue, "running").await;
    assert_eq!(
        update(&world).await.unwrap_err(),
        "An agent is working on WID-1; update the branch when its turn ends"
    );

    set_run(&world, run, "succeeded", Some("hul-1")).await;
    open_pr_job(&world, issue, "queued", run).await;
    assert_eq!(update(&world).await.unwrap_err(), unpushed, "pending push");

    sqlx::query("update runner_jobs set status = 'failed' where issue_id = ?")
        .bind(issue)
        .execute(&world.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(
        update(&world).await.unwrap_err(),
        unpushed,
        "the newest head was never pushed"
    );
    assert_eq!(world.fake.lock().unwrap().upkeep.update_asks, 0);

    // Once that head is pushed, the update goes through.
    open_pr_job(&world, issue, "succeeded", run).await;
    let returned = update(&world).await.unwrap();
    assert_eq!(returned["headSha"], updated(HEAD));
}

/// Done when 3: a merged or a closed pull request offers neither action,
/// and a press is refused with the gate's sentence.
#[tokio::test]
async fn neither_action_on_a_merged_or_closed_pull_request() {
    for (merged, refusal) in [
        (true, "This pull request is already merged"),
        (false, "This pull request is closed"),
    ] {
        let (world, issue) = linked("failure").await;
        {
            let mut fake = world.fake.lock().unwrap();
            let pull = &mut fake.pulls[0];
            pull["state"] = json!("closed");
            pull["closed_at"] = json!(Utc::now().to_rfc3339());
            pull["updated_at"] = json!((Utc::now() + Span::seconds(5)).to_rfc3339());
            if merged {
                pull["merged"] = json!(true);
                pull["merged_at"] = json!(Utc::now().to_rfc3339());
            }
        }
        world.engine.sync_pull_requests(None).await.unwrap();
        let cached = row(&world, issue).await;
        assert_eq!(cached["state"], "closed", "{refusal}");
        assert_eq!(cached["canRerunChecks"], false, "{refusal}");
        assert_eq!(cached["canUpdateBranch"], false, "{refusal}");
        assert_eq!(cached["behindBy"], Value::Null, "{refusal}");
        assert_eq!(rerun(&world).await.unwrap_err(), refusal);
        assert_eq!(update(&world).await.unwrap_err(), refusal);
        let fake = world.fake.lock().unwrap();
        assert!(fake.upkeep.reruns.is_empty());
        assert_eq!(fake.upkeep.update_asks, 0);
    }
}

#[tokio::test]
async fn without_a_token_both_say_why_and_ask_nothing() {
    let (world, issue) = linked("failure").await;
    world.engine.clear_github_token().await.unwrap();
    let cached = row(&world, issue).await;
    assert_eq!(cached["upkeepBlockedReason"], NO_TOKEN_REASON);
    assert_eq!(rerun(&world).await.unwrap_err(), NO_TOKEN_REASON);
    assert_eq!(update(&world).await.unwrap_err(), NO_TOKEN_REASON);
    let fake = world.fake.lock().unwrap();
    assert!(fake.upkeep.reruns.is_empty());
    assert_eq!(fake.upkeep.update_asks, 0);
}

/// A compare call that fails is logged and reads as not asked, so the head
/// that did not move keeps its cached count; a rate limit propagates.
#[tokio::test]
async fn a_failed_compare_keeps_the_cached_count_and_a_rate_limit_stops() {
    let (world, issue) = linked("failure").await;
    world.fake.lock().unwrap().upkeep.compare_refusal = Some(Refusal::new(500, "Server Error"));
    let returned = rerun(&world).await.unwrap();
    assert_eq!(returned["behindBy"], 3);
    assert_eq!(row(&world, issue).await["behindBy"], 3);

    let (world, _) = linked("failure").await;
    world.fake.lock().unwrap().upkeep.compare_refusal =
        Some(Refusal::rate_limited(403, "API rate limit exceeded"));
    let refused = rerun(&world).await.unwrap_err();
    assert!(refused.contains("API rate limit exceeded"), "{refused}");
    assert!(world.fake.lock().unwrap().upkeep.reruns.is_empty());
}

#[tokio::test]
async fn a_task_without_a_pull_request_has_none() {
    let world = world().await;
    let issue = world.task("in_progress", 0).await;
    sqlx::query("update issues set pr_number = null where id = ?")
        .bind(issue)
        .execute(&world.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(row(&world, issue).await, Value::Null);
}

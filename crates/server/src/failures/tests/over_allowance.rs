//! A light run the runner stopped for using more than its allowance without
//! asking for build room is run again once, told to ask first; a run that
//! waited too long for room goes to a person.

use super::*;

/// The section the next try's prompt carries.
const ASK_FIRST_HEADING: &str = "# Your previous try was stopped";
const ASK_FIRST_LINE: &str = "The previous try of this turn used more than the memory a turn starts with, without asking for build room, and was stopped. Call ask_for_build_room and wait for granted before you build, run tests or start anything else heavy.";

/// The task's line when Hulahoop ran such a turn again by itself.
const ASKED_FIRST: &str = "Ran again by itself: it used more than the memory a turn starts with, without asking for build room; this try is told to ask first (Hulahoop's own reading). Cancel the run to stop it.";

/// The runner's report of a light run it stopped over its allowance.
fn over_allowance() -> Value {
    json!({
        "status": "failed",
        "error": "this run was stopped because it used more than the 1024 MB a turn starts with, without asking for build room: it held 1800 MB, 1500 MB of it in cargo. It is started again by itself and told to ask first.",
        "stop_kind": "over_allowance",
        "peakMemoryBytes": 1_900_000_000_i64,
    })
}

/// The prompt `run` is given, as the claim builds it after composing.
async fn prompt_of(stage: &Stage, run: Uuid) -> String {
    let run = RunService::new(&stage.engine.db).get(run).await.unwrap();
    stage
        .engine
        .told_to_ask_first("# The task\nDo the work.\n".to_string(), &run)
        .await
        .unwrap()
}

#[tokio::test]
async fn over_its_allowance_a_run_is_started_again_once_and_told_to_ask_first() {
    let stage = ready("over-allowance").await;

    stage.finish(over_allowance()).await;

    let again = the_remedy_run(&stage).await;
    assert_eq!(again.status, "queued");
    assert_eq!(again.not_before, None, "it starts now");
    assert_eq!(
        again.memory_floor_bytes, None,
        "a light run that never asked gets no memory floor"
    );
    let comments = server_comments(&stage).await;
    assert!(comments.contains(&ASKED_FIRST.to_string()), "{comments:?}");
    let remedies = remedies(&stage).await;
    assert_eq!(remedies.len(), 1);
    assert_eq!(
        (remedies[0].reading.as_str(), remedies[0].source.as_str()),
        ("out_of_memory", "own")
    );
    assert_eq!(remedies[0].next_run_id, Some(again.id));

    let prompt = prompt_of(&stage, again.id).await;
    assert!(prompt.starts_with("# The task\nDo the work.\n"), "{prompt}");
    assert!(prompt.contains(ASK_FIRST_HEADING), "{prompt}");
    assert!(prompt.contains(ASK_FIRST_LINE), "{prompt}");

    claim_and_finish(&stage, again.id, over_allowance()).await;

    assert_eq!(later_runs(&stage).await.len(), 1, "the bound is one");
    assert_eq!(
        stage.status().await,
        "blocked",
        "the second goes to a person"
    );
}

#[tokio::test]
async fn a_run_after_another_ending_is_not_told_to_ask_first() {
    let stage = ready("not-over-allowance").await;
    let prompt = prompt_of(&stage, stage.run).await;
    assert!(
        !prompt.contains(ASK_FIRST_HEADING),
        "no run before it: {prompt}"
    );

    stage
        .finish(json!({
            "status": "failed",
            "error": "Reworded: the runner made room on the host by stopping this run (9 GB in use).",
            "stop_kind": "memory_queued",
            "peakMemoryBytes": 4_000_000_000_i64,
        }))
        .await;

    let again = the_remedy_run(&stage).await;
    let prompt = prompt_of(&stage, again.id).await;
    assert_eq!(prompt, "# The task\nDo the work.\n", "unchanged");
}

#[tokio::test]
async fn a_run_after_a_succeeded_run_is_not_told_to_ask_first() {
    let stage = ready("after-success").await;
    let pool = &stage.engine.db.pool;
    let finished = Utc::now().to_rfc3339();
    sqlx::query(
        "update runs set status = 'succeeded', stop_kind = null, finished_at = ? where id = ?",
    )
    .bind(&finished)
    .bind(stage.run)
    .execute(pool)
    .await
    .unwrap();
    let next = Uuid::now_v7();
    sqlx::query(
        "insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) \
         select ?, issue_id, repo_id, agent_id, 2, base_bookmark, prompt_revision, artifact_dir, 'queued', model, ? from runs where id = ?",
    )
    .bind(next)
    .bind(Utc::now() + Duration::seconds(1))
    .bind(stage.run)
    .execute(pool)
    .await
    .unwrap();

    let prompt = prompt_of(&stage, next).await;
    assert_eq!(prompt, "# The task\nDo the work.\n", "unchanged");
}

#[tokio::test]
async fn a_run_that_waited_too_long_for_room_goes_to_a_person() {
    let stage = ready("room-wait").await;

    stage
        .finish(json!({
            "status": "failed",
            "error": "no build room came free in 240 minutes, so the run was stopped",
            "stop_kind": "room_wait",
        }))
        .await;

    assert!(later_runs(&stage).await.is_empty(), "not started again");
    assert_eq!(stage.status().await, "blocked");
}

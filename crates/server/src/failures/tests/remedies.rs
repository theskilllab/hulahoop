//! Each reading's remedy, its bound, and what the task says about it.

use super::times::assert_worded_by_the_app;
use super::*;
use crate::services::IssueLinkService;
use chrono::SecondsFormat;

const GIB: i64 = 1 << 30;

/// The line the task carries when Hulahoop ran a turn again by itself.
fn ran_again(phrase: &str, who: &str) -> String {
    format!("Ran again by itself: {phrase} ({who}). Cancel the run to stop it.")
}

#[tokio::test]
async fn an_expired_sign_in_runs_the_turn_again_once_with_no_model() {
    let stage = ready("auth-own").await;
    let turns = turns_used(&stage).await;

    stage.finish(session_expired()).await;

    let again = the_remedy_run(&stage).await;
    assert_eq!(again.status, "queued");
    assert_eq!(
        again.agent_id,
        runs(&stage).await[0].agent_id,
        "the same agent's turn"
    );
    assert_eq!(again.not_before, None, "it starts now");
    assert_ne!(stage.status().await, "blocked");
    assert_eq!(turns_used(&stage).await, turns, "no turn is spent");
    assert_eq!(
        attempts(&stage).await,
        1,
        "the run started again is no attempt"
    );
    let comments = server_comments(&stage).await;
    let line = ran_again("the sign-in had expired", "Hulahoop's own reading");
    assert!(comments.contains(&line), "{comments:?}");
    let remedies = remedies(&stage).await;
    assert_eq!(remedies.len(), 1);
    assert_eq!(
        (
            remedies[0].reading.as_str(),
            remedies[0].source.as_str(),
            remedies[0].remedy.as_str()
        ),
        ("auth", "own", "again")
    );
    assert_eq!(remedies[0].run_id, stage.run);
    assert_eq!(remedies[0].next_run_id, Some(again.id));

    claim_and_finish(&stage, again.id, session_expired()).await;

    assert_eq!(later_runs(&stage).await.len(), 1, "the bound is one");
    assert_eq!(stage.status().await, "blocked");
    let (note, pinned) = stage.last_note().await.unwrap();
    assert!(pinned);
    assert!(note.contains("Sign in again in Connectors"), "{note}");
    assert!(
        note.contains("Hulahoop ran this turn again by itself 1 time"),
        "{note}"
    );
}

#[tokio::test]
async fn a_sure_auth_reading_from_the_model_runs_the_turn_again() {
    let stage = ready("auth-model").await;
    stage.connect().await;
    stage.answers(json!({ "failure": choice("auth", 0.98) }));

    stage
        .finish(json!({ "status": "failed", "error": "401 Unauthorized: token expired" }))
        .await;

    let again = the_remedy_run(&stage).await;
    let rows = failure_rows(&stage, stage.run).await;
    assert!(rows[0].used, "the model's reading was acted on");
    let remedies = remedies(&stage).await;
    assert_eq!(remedies[0].source, "model");
    assert_eq!(remedies[0].decision_id, Some(rows[0].id));
    assert_eq!(remedies[0].next_run_id, Some(again.id));
    let comments = server_comments(&stage).await;
    let line = ran_again("the sign-in had expired", "Jev, 98%");
    assert!(comments.contains(&line), "{comments:?}");
}

#[tokio::test]
async fn an_unsure_auth_reading_changes_nothing() {
    let stage = ready("auth-unsure").await;
    stage.connect().await;
    stage.answers(json!({ "failure": choice("auth", 0.5) }));

    stage
        .finish(json!({ "status": "failed", "error": "401 Unauthorized: token expired" }))
        .await;

    assert!(later_runs(&stage).await.is_empty());
    assert_eq!(stage.status().await, "blocked", "as today");
    assert!(!failure_rows(&stage, stage.run).await[0].used);
    assert!(remedies(&stage).await.is_empty());
}

#[tokio::test]
async fn out_of_memory_queues_the_turn_once_with_the_larger_need() {
    let stage = ready("oom").await;

    stage.finish(out_of_memory()).await;

    let again = the_remedy_run(&stage).await;
    assert_eq!(again.status, "queued");
    let floor = again
        .memory_floor_bytes
        .expect("the larger need is recorded");
    assert!(floor >= 4_000_000_000 * 3 / 2, "{floor}");
    let comments = server_comments(&stage).await;
    assert!(
        comments.iter().any(|c| c
            .starts_with("Ran again by itself: it ran out of memory; it starts when about")
            && c.contains("Hulahoop's own reading")),
        "{comments:?}"
    );
    assert_eq!(remedies(&stage).await[0].remedy, "again_with_memory");

    claim_and_finish(&stage, again.id, out_of_memory()).await;

    assert_eq!(later_runs(&stage).await.len(), 1, "the bound is one");
    assert_eq!(stage.status().await, "blocked");
}

#[tokio::test]
async fn a_passing_fault_runs_again_after_a_wait_at_most_twice() {
    let stage = ready("passing").await;
    stage.connect().await;
    stage.answers(json!({ "failure": choice("rate_limit", 0.95) }));

    stage
        .finish(json!({ "status": "failed", "error": "429 Too Many Requests" }))
        .await;

    let first = the_remedy_run(&stage).await;
    let wait = seconds_from_now(first.not_before.as_deref());
    assert!((90..=150).contains(&wait), "about 2 minutes, got {wait}s");
    // The stored sentence holds the moment as a token; the app words it in
    // the device's clock.
    let at = DateTime::parse_from_rfc3339(first.not_before.as_deref().unwrap()).unwrap();
    let token = format!(
        "{{at:{}}}",
        at.with_timezone(&Utc)
            .to_rfc3339_opts(SecondsFormat::Secs, true)
    );
    let held = RunService::new(&stage.engine.db)
        .get(first.id)
        .await
        .unwrap();
    assert_eq!(held.wait_reason, Some(format!("Tries again at {token}")));
    assert_worded_by_the_app(held.wait_reason.as_deref().unwrap(), &token);
    assert_eq!(held.wait_detail, None);
    assert_eq!(stage.status().await, "in_progress");
    let comments = server_comments(&stage).await;
    let line = comments
        .iter()
        .find(|c| c.starts_with("Ran again by itself: the provider asked to slow down"))
        .unwrap_or_else(|| panic!("{comments:?}"));
    assert!(line.contains("(Jev, 95%)"), "{line}");
    assert_worded_by_the_app(line, &token);

    stage.answers(json!({ "failure": choice("network", 0.95) }));
    claim_and_finish(
        &stage,
        first.id,
        json!({ "status": "failed", "error": "502 Bad Gateway" }),
    )
    .await;

    let later = later_runs(&stage).await;
    assert_eq!(later.len(), 2, "{later:?}");
    let wait = seconds_from_now(later[1].not_before.as_deref());
    assert!((540..=660).contains(&wait), "about 10 minutes, got {wait}s");

    claim_and_finish(
        &stage,
        later[1].id,
        json!({ "status": "failed", "error": "502 Bad Gateway" }),
    )
    .await;

    assert_eq!(
        later_runs(&stage).await.len(),
        2,
        "the bound is two, shared"
    );
    assert_eq!(stage.status().await, "blocked");
    let (note, _) = stage.last_note().await.unwrap();
    assert!(
        note.contains("Hulahoop ran this turn again by itself 2 times"),
        "{note}"
    );
}

#[tokio::test]
async fn without_a_model_a_rate_limit_is_blocked_as_today() {
    let stage = ready("passing-none").await;

    stage
        .finish(
            json!({ "status": "failed", "error": "429 Too Many Requests: rate limit exceeded" }),
        )
        .await;

    assert!(
        later_runs(&stage).await.is_empty(),
        "a keyword is not a certain reading"
    );
    assert_eq!(stage.status().await, "blocked");
}

#[tokio::test]
async fn a_failed_setup_is_never_run_again_by_itself() {
    let stage = ready("setup-own").await;
    stage.connect().await;
    // Hulahoop's own reading wins over a sure model.
    stage.answers(json!({ "failure": choice("network", 0.99) }));

    stage.finish(setup_failed()).await;

    assert!(later_runs(&stage).await.is_empty());
    assert_eq!(stage.status().await, "blocked");
    let (note, _) = stage.last_note().await.unwrap();
    assert!(
        note.contains("Lockfile is broken"),
        "the setup output is quoted: {note}"
    );
    assert!(!failure_rows(&stage, stage.run).await[0].used);
}

#[tokio::test]
async fn a_task_that_cannot_be_done_is_blocked_with_the_reading() {
    let stage = ready("task").await;
    stage.connect().await;
    stage.answers(json!({ "failure": choice("task", 0.9) }));

    stage
        .finish(json!({
            "status": "failed",
            "error": "the task asks for two contradictory outputs from one function",
        }))
        .await;

    assert!(later_runs(&stage).await.is_empty());
    assert_eq!(stage.status().await, "blocked");
    let (note, pinned) = stage.last_note().await.unwrap();
    assert!(pinned);
    assert!(
        note.contains("Read as: the task cannot be done as written (Jev, 90%)."),
        "{note}"
    );
    assert!(note.contains("two contradictory outputs"), "{note}");
}

#[tokio::test]
async fn a_remedy_run_a_person_cancels_starts_nothing_further() {
    let stage = ready("cancel").await;
    stage.finish(session_expired()).await;
    let again = the_remedy_run(&stage).await;

    stage.engine.cancel_run(again.id).await.unwrap();

    let later = later_runs(&stage).await;
    assert_eq!(later.len(), 1, "{later:?}");
    assert_eq!(later[0].status, "cancelled");
}

#[tokio::test]
async fn a_remedy_the_run_cap_refuses_falls_back_to_today() {
    let stage = ready("cap").await;
    let (repo, agent): (Uuid, Uuid) =
        sqlx::query_as("select repo_id, agent_id from runs where id = ?")
            .bind(stage.run)
            .fetch_one(&stage.engine.db.pool)
            .await
            .unwrap();
    for _ in 0..hulahoop_core::RUNS_PER_ISSUE {
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, failure_category, created_at, finished_at) values (?,?,?,?,1,'main','prompt','/tmp','failed','model-x','other',?,?)")
            .bind(Uuid::now_v7())
            .bind(stage.issue)
            .bind(repo)
            .bind(agent)
            .bind(Utc::now().to_rfc3339())
            .bind(Utc::now().to_rfc3339())
            .execute(&stage.engine.db.pool)
            .await
            .unwrap();
    }
    let before = runs(&stage).await.len();

    stage.finish(session_expired()).await;

    assert_eq!(runs(&stage).await.len(), before, "no run starts");
    assert_eq!(stage.status().await, "blocked");
    let (note, _) = stage.last_note().await.unwrap();
    assert!(note.contains("Sign in again in Connectors"), "{note}");
    assert!(
        remedies(&stage)
            .await
            .iter()
            .all(|remedy| remedy.next_run_id.is_none()),
        "no remedy row points at a run"
    );
}

#[tokio::test]
async fn a_memory_floor_is_never_below_what_the_run_used() {
    let stage = ready("oom-floor").await;
    let mut report = out_of_memory();
    report["peakMemoryBytes"] = json!(8 * GIB);

    stage.finish(report).await;

    let again = the_remedy_run(&stage).await;
    assert!(again.memory_floor_bytes.unwrap_or_default() >= 12 * GIB);
}

/// D5: running a failed turn again is no new start. It passes a hold the
/// task came under mid-turn, and does not let the task through for good.
#[tokio::test]
async fn a_turn_run_again_passes_a_hold_and_lets_nothing_through() {
    let stage = ready("held").await;
    let pool = &stage.engine.db.pool;
    let (workspace, project): (Uuid, Uuid) =
        sqlx::query_as("select workspace_id, project_id from issues where id = ?")
            .bind(stage.issue)
            .fetch_one(pool)
            .await
            .unwrap();
    let before = Uuid::now_v7();
    let at = Utc::now().to_rfc3339();
    sqlx::query("insert into issues (id, workspace_id, project_id, issue_key, number, title, status, created_at, updated_at) values (?,?,?,'DEC-2',2,'Before','todo',?,?)")
        .bind(before).bind(workspace).bind(project).bind(&at).bind(&at)
        .execute(pool).await.unwrap();
    IssueLinkService::new(&stage.engine.db)
        .add_after(stage.issue, before, &at)
        .await
        .unwrap();

    stage.finish(session_expired()).await;

    let again = the_remedy_run(&stage).await;
    assert_eq!(again.status, "queued", "the hold does not stop it");
    let let_through: Option<String> =
        sqlx::query_scalar("select let_through_at from issues where id = ?")
            .bind(stage.issue)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(let_through, None, "no person started the task");
}

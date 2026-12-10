//! Each way a run can fail leads to a reading (the plan's W1-W6).

use super::*;

/// The ways a run fails, as the plan lists them.
#[derive(Debug, Clone, Copy)]
enum Way {
    /// W1: the runner reports the run failed.
    Reported,
    /// W2: the repository's setup failed before the agent started.
    Setup,
    /// W3: the runner reports the run timed out.
    TimedOut,
    /// W4: the turn owed a result and did nothing.
    Owed,
    /// W5: the runner stopped heartbeating and the server declared it dead.
    Dead,
    /// W6: the server could not finish the run.
    Server,
}

async fn fail(stage: &Stage, way: Way) {
    let completion = match way {
        Way::Reported => json!({ "status": "failed", "error": "the agent exited with Some(1)" }),
        Way::Setup => setup_failed(),
        Way::TimedOut => json!({ "status": "timed_out" }),
        Way::Owed => json!({ "status": "succeeded" }),
        Way::Dead => {
            let dead = stage.engine.reap_dead_runs().await.unwrap();
            assert_eq!(dead.len(), 1);
            return;
        }
        Way::Server => {
            let agent: Uuid = sqlx::query_scalar("select agent_id from runs where id = ?")
                .bind(stage.run)
                .fetch_one(&stage.engine.db.pool)
                .await
                .unwrap();
            stage
                .engine
                .finish_server_error(stage.issue, agent, "a column was null", stage.run)
                .await
                .unwrap();
            return;
        }
    };
    stage.finish(completion).await;
}

/// With a model connected, the way leaves one `failure` decision row.
async fn read_with_a_model(way: Way) {
    let stage = ready(&format!("way-{way:?}")).await;
    stage.connect().await;
    // An answer with no remedy, so only the reading is measured.
    stage.answers(json!({ "failure": choice("other", 0.95) }));

    fail(&stage, way).await;

    let rows = failure_rows(&stage, stage.run).await;
    assert_eq!(rows.len(), 1, "{way:?} was read once: {rows:?}");
    assert_eq!(rows[0].answer.as_deref(), Some("other"));
    assert_eq!(failure_requests(&stage).len(), 1);
}

/// With none connected, the way stores nothing, errors nowhere and waits for
/// nothing.
async fn read_without_a_model(way: Way) {
    let stage = ready(&format!("way-none-{way:?}")).await;
    let started = Instant::now();

    fail(&stage, way).await;

    assert!(started.elapsed() < StdDuration::from_secs(10));
    assert!(stage.decisions().await.is_empty());
    assert!(stage.fake.lock().unwrap().asked.is_empty());
}

#[tokio::test]
async fn a_failure_the_runner_reports_is_read() {
    read_with_a_model(Way::Reported).await;
    read_without_a_model(Way::Reported).await;
}

#[tokio::test]
async fn a_failure_in_setup_is_read() {
    read_with_a_model(Way::Setup).await;
    read_without_a_model(Way::Setup).await;
}

#[tokio::test]
async fn a_timed_out_run_is_read() {
    read_with_a_model(Way::TimedOut).await;
    read_without_a_model(Way::TimedOut).await;
}

#[tokio::test]
async fn a_turn_that_owed_a_result_and_did_nothing_is_read() {
    read_with_a_model(Way::Owed).await;
    read_without_a_model(Way::Owed).await;
}

#[tokio::test]
async fn a_run_declared_dead_is_read() {
    read_with_a_model(Way::Dead).await;
    read_without_a_model(Way::Dead).await;
}

#[tokio::test]
async fn a_run_the_server_could_not_finish_is_read_and_nothing_else_changes() {
    read_with_a_model(Way::Server).await;
    read_without_a_model(Way::Server).await;

    let stage = ready("way-server-model").await;
    stage.connect().await;
    stage.answers(json!({ "failure": choice("auth", 0.99) }));
    fail(&stage, Way::Server).await;
    assert!(
        later_runs(&stage).await.is_empty(),
        "a server failure is read, not acted on"
    );
    assert_eq!(stage.status().await, "in_progress");
}

/// A run whose runner went quiet during setup: no run log, and the cause in
/// the setup log of its folder.
async fn dead_in_setup(stage: &Stage) {
    let directory: String = sqlx::query_scalar("select artifact_dir from runs where id = ?")
        .bind(stage.run)
        .fetch_one(&stage.engine.db.pool)
        .await
        .unwrap();
    fs::create_dir_all(&directory).unwrap();
    fs::write(
        format!("{directory}/setup.log"),
        "$ pnpm install --frozen-lockfile\nERR_PNPM_OUTDATED_LOCKFILE  Cannot install with \"frozen-lockfile\" because pnpm-lock.yaml is not up to date\n",
    )
    .unwrap();
    stage.engine.reap_dead_runs().await.unwrap();
}

/// The task and its runs, untouched for long enough that the sweep looks at
/// it.
async fn settle(stage: &Stage) {
    let ago = (Utc::now() - Duration::minutes(5)).to_rfc3339();
    sqlx::query("update issues set updated_at = ? where id = ?")
        .bind(&ago)
        .bind(stage.issue)
        .execute(&stage.engine.db.pool)
        .await
        .unwrap();
    sqlx::query("update runs set created_at = ?, finished_at = ? where issue_id = ?")
        .bind(&ago)
        .bind(&ago)
        .bind(stage.issue)
        .execute(&stage.engine.db.pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_dead_run_is_read_from_its_setup_log_and_not_started_again_blindly() {
    let stage = ready("dead-setup").await;
    stage.connect().await;
    stage.answers(json!({ "failure": choice("setup", 0.93) }));

    dead_in_setup(&stage).await;

    let asked = failure_requests(&stage);
    assert_eq!(asked.len(), 1);
    let state = asked[0]["state"].as_str().unwrap_or_default();
    assert!(
        state.contains("Cannot install with \"frozen-lockfile\""),
        "{state}"
    );
    assert!(state.contains("the runner stopped heartbeating"), "{state}");
    let rows = failure_rows(&stage, stage.run).await;
    assert_eq!(rows[0].answer.as_deref(), Some("setup"));
    assert!(rows[0].used);
    assert_eq!(stage.status().await, "blocked");

    settle(&stage).await;
    stage.engine.resume_owed_turns().await.unwrap();
    assert!(
        later_runs(&stage).await.is_empty(),
        "the sweep starts nothing"
    );
}

#[tokio::test]
async fn without_a_model_a_dead_run_is_started_once_by_the_sweep_as_today() {
    let stage = ready("dead-none").await;

    dead_in_setup(&stage).await;
    settle(&stage).await;
    stage.engine.resume_owed_turns().await.unwrap();

    assert_eq!(later_runs(&stage).await.len(), 1);
    assert!(stage.decisions().await.is_empty());
}

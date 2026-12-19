use super::*;
use crate::services::runs::{DiffSize, Finished, NewRun, RunMetrics};
use chrono::{Duration, Utc};
use sea_orm::TransactionTrait;

/// Queue a run on the task through the service.
async fn queue(db: &Db, issue: Uuid, agent: Uuid) -> Uuid {
    let id = Uuid::now_v7();
    let tx = db.orm.begin().await.unwrap();
    RunService::create_in(
        &tx,
        NewRun {
            id,
            issue_id: issue,
            repo_id: None,
            agent_id: agent,
            model: "model-x",
            adapter: "pi",
            connector: Some("openrouter"),
            price_in_per_million: Some(3.0),
            price_out_per_million: Some(15.0),
            attempt: 1,
            base_bookmark: "main",
            base_revision: None,
            prompt_revision: "prompt",
            artifact_dir: "/tmp/run",
            parent_run_id: None,
            not_before: None,
            memory_floor_bytes: None,
            wait_reason: None,
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    id
}

async fn set_status(db: &Db, id: Uuid, status: &str) {
    sqlx::query("update runs set status = ? where id = ?")
        .bind(status)
        .bind(id)
        .execute(&db.pool)
        .await
        .unwrap();
}

fn report<'a>(status: &'a str, head: Option<&'a str>) -> Finished<'a> {
    Finished {
        status,
        exit_code: Some(0),
        error: None,
        diff_sha: "sha",
        flags: "[]",
        changed_paths: r#"["src/a.rs"]"#,
        head_revision: head,
        commit_name: Some("Agent"),
        commit_email: None,
        tokens_in: 100,
        tokens_out: 20,
        summary: Some("done"),
        finished_at: "2026-12-01T11:00:00+00:00",
        stop_kind: None,
    }
}

#[tokio::test]
async fn a_new_run_is_queued_with_the_connector_and_prices_it_was_given() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    let id = queue(&db, issue, agent).await;

    let run = runs.get(id).await.unwrap();
    assert_eq!(run.status, "queued");
    assert_eq!(run.connector_id.as_deref(), Some("openrouter"));
    assert_eq!(run.price_in_per_million, Some(3.0));
    assert_eq!(run.adapter_snapshot.as_deref(), Some("pi"));
    assert_eq!(
        runs.live_on(issue).await.unwrap().map(|run| run.id),
        Some(id)
    );
}

#[tokio::test]
async fn a_heartbeat_keeps_the_process_group_until_zero_says_it_exited() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    let id = queue(&db, issue, agent).await;
    set_status(&db, id, "running").await;
    let soon = Utc::now() + Duration::seconds(60);
    assert_eq!(
        runs.silent_since(soon).await.unwrap().len(),
        1,
        "it never sent one"
    );

    runs.heartbeat(id, Some(41), Some(40)).await.unwrap();
    runs.heartbeat(id, None, None).await.unwrap();
    assert_eq!(
        runs.get(id).await.unwrap().pgid,
        Some(40),
        "naming none keeps it"
    );
    assert!(runs
        .silent_since(Utc::now() - Duration::seconds(60))
        .await
        .unwrap()
        .is_empty());
    assert_eq!(runs.silent_since(soon).await.unwrap().len(), 1);

    runs.heartbeat(id, Some(0), Some(0)).await.unwrap();
    assert_eq!(runs.get(id).await.unwrap().pgid, None);
}

#[tokio::test]
async fn a_report_ends_the_run_and_keeps_a_head_it_does_not_name() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    let id = queue(&db, issue, agent).await;

    runs.set_head(id, "issue/x/head/1", Some("aaa"))
        .await
        .unwrap();
    runs.finish(id, report("succeeded", None)).await.unwrap();
    let ended = runs.get(id).await.unwrap();
    assert_eq!(ended.status, "succeeded");
    assert_eq!(ended.head_revision.as_deref(), Some("aaa"));
    assert_eq!(ended.summary.as_deref(), Some("done"));
    assert!(ended.finished_at.is_some());

    runs.finish(id, report("succeeded", Some("bbb")))
        .await
        .unwrap();
    assert_eq!(
        runs.get(id).await.unwrap().head_revision.as_deref(),
        Some("bbb")
    );
    runs.set_head(id, "issue/x/head/1", None).await.unwrap();
    assert_eq!(
        runs.get(id).await.unwrap().head_revision.as_deref(),
        Some("bbb")
    );
}

#[tokio::test]
async fn a_runs_diff_size_is_read_back_and_a_new_run_has_none() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    let id = queue(&db, issue, agent).await;
    let fresh = runs.get(id).await.unwrap();
    assert_eq!((fresh.additions, fresh.deletions), (None, None));

    runs.set_diff_size(
        id,
        DiffSize {
            additions: 43,
            deletions: 1,
        },
    )
    .await
    .unwrap();
    let sized = runs.get(id).await.unwrap();
    assert_eq!((sized.additions, sized.deletions), (Some(43), Some(1)));
}

#[tokio::test]
async fn a_run_ended_without_a_report_keeps_its_tokens_unless_given_new_ones() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    let id = queue(&db, issue, agent).await;

    runs.end_without_report(id, "cancelled", "cancelled by a human", None, Some((7, 3)))
        .await
        .unwrap();
    let cancelled = runs.get(id).await.unwrap();
    assert_eq!(
        (
            cancelled.status.as_str(),
            cancelled.tokens_in,
            cancelled.tokens_out
        ),
        ("cancelled", 7, 3)
    );

    runs.end_without_report(
        id,
        "failed",
        "the server could not finish this run",
        Some("server_error"),
        None,
    )
    .await
    .unwrap();
    let failed = runs.get(id).await.unwrap();
    assert_eq!((failed.status.as_str(), failed.tokens_in), ("failed", 7));
    assert_eq!(failed.stop_kind.as_deref(), Some("server_error"));
    assert_eq!(cancelled.stop_kind, None);
    assert_eq!(
        failed.error.as_deref(),
        Some("the server could not finish this run")
    );
}

#[tokio::test]
async fn metrics_and_the_failure_category_are_recorded_and_replaced() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    let id = queue(&db, issue, agent).await;
    assert_eq!(runs.failure_category(id).await.unwrap(), None);

    runs.record_metrics(
        id,
        RunMetrics {
            tokens_in: 1000,
            tokens_out: 200,
            cache_read_tokens: Some(50),
            cache_write_tokens: None,
            model_turns: Some(4),
            tool_calls: Some(9),
            actual_model: Some("model-y"),
            api_equivalent_usd: Some(0.5),
            actual_cost_usd: None,
            cost_source: Some("reported"),
            failure_category: Some("other"),
        },
    )
    .await
    .unwrap();
    let run = runs.get(id).await.unwrap();
    assert_eq!(
        (run.tokens_in, run.model_turns, run.tool_calls),
        (1000, Some(4), Some(9))
    );
    assert_eq!(
        runs.failure_category(id).await.unwrap().as_deref(),
        Some("other")
    );

    runs.set_failure_category(id, "provider").await.unwrap();
    assert_eq!(
        runs.failure_category(id).await.unwrap().as_deref(),
        Some("provider")
    );
}

#[tokio::test]
async fn billing_is_recorded_once_and_only_while_the_run_is_running() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    let id = queue(&db, issue, agent).await;

    runs.set_billing(id, "api", Some("openrouter"), "connector")
        .await
        .unwrap();
    assert_eq!(
        runs.get(id).await.unwrap().billing_source,
        None,
        "it is still queued"
    );
    let unset = runs.get(id).await.unwrap().sandbox;
    runs.set_sandbox_while_running(id, "off").await.unwrap();
    assert_eq!(
        runs.get(id).await.unwrap().sandbox,
        unset,
        "it is still queued"
    );

    set_status(&db, id, "running").await;
    runs.set_billing(id, "api", Some("openrouter"), "connector")
        .await
        .unwrap();
    runs.set_billing(id, "subscription", None, "login")
        .await
        .unwrap();
    assert_eq!(
        runs.get(id).await.unwrap().billing_source.as_deref(),
        Some("api")
    );
    runs.set_sandbox_while_running(id, "off").await.unwrap();
    runs.set_sandbox(id, "bubblewrap").await.unwrap();
    assert_eq!(runs.get(id).await.unwrap().sandbox, "bubblewrap");

    assert_eq!(
        runs.issued_login(id).await.unwrap(),
        Some(("running".into(), None))
    );
    runs.set_issued_login(id, Some("mark".into()))
        .await
        .unwrap();
    assert_eq!(
        runs.issued_login(id).await.unwrap(),
        Some(("running".into(), Some("mark".into())))
    );
    assert_eq!(runs.issued_login(Uuid::now_v7()).await.unwrap(), None);
}

#[tokio::test]
async fn cancelled_and_lost_runs_are_not_attempts_at_the_work() {
    let (db, issue, agent) = task().await;
    let runs = RunService::new(&db);
    let since = "2026-12-01T10:00:00+00:00";
    run(&db, issue, agent, 1, "succeeded", None).await;
    run(&db, issue, agent, 2, "failed", None).await;
    let cancelled = run(&db, issue, agent, 3, "cancelled", None).await;
    let lost = run(&db, issue, agent, 4, "failed", None).await;
    runs.set_failure_category(lost, "runner").await.unwrap();
    runs.set_failure_category(cancelled, "runner")
        .await
        .unwrap();

    assert_eq!(runs.attempts_since(issue, since).await.unwrap(), 2);
    assert_eq!(
        runs.not_attempts_since(issue, since).await.unwrap(),
        (1, 1),
        "a cancelled run counts as cancelled only"
    );
    assert_eq!(
        runs.attempts_since(issue, "2026-12-01T10:02:00+00:00")
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        runs.not_attempts_since(issue, "2026-12-02T00:00:00+00:00")
            .await
            .unwrap(),
        (0, 0)
    );
}

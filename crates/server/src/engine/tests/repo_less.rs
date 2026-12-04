use super::{Engine, RunCompletion};
use crate::db::Db;
use crate::services::IssueService;
use chrono::{Duration, Utc};
use std::path::{Path, PathBuf};
use std::time::Duration as StdDuration;
use std::{env, fs};
use tokio::time;
use uuid::Uuid;

const DOC: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: In progress\n\n## In progress\n\nUsers: @Developer\n\nNext: Done\n\n## Blocked\n\nUsers: human\n\nNext: In progress\n\n## Done\n\nUsers: human\n\nNext: none\n";

/// A workspace with one agent and no repository anywhere, and the
/// workflow above.
pub(super) async fn fixture(tag: &str) -> (PathBuf, Engine, Uuid, Uuid) {
    let directory = env::temp_dir().join(format!("hulahoop-repo-less-{tag}-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let developer = Uuid::now_v7();
    let now = Utc::now() - Duration::seconds(3);
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,'Developer','pi','model-x',?,?)")
            .bind(developer).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    let engine = Engine::new(db);
    engine.set_workflow(workspace, DOC).await.unwrap();
    (directory, engine, workspace, developer)
}

/// A task with no project and no repository, in progress.
pub(super) async fn task(engine: &Engine, workspace: Uuid, number: i64) -> Uuid {
    let issue = Uuid::now_v7();
    let now = Utc::now();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,null,null,?,?,'Task','in_progress',?,?)")
            .bind(issue).bind(workspace).bind(format!("TSK-{number}")).bind(number)
            .bind(now).bind(now).execute(&engine.db.pool).await.unwrap();
    issue
}

/// A succeeded completion. A `question` or `verdict` is recorded for
/// `run` as the tools record it; the completion itself carries neither.
async fn finished(
    engine: &Engine,
    run: Uuid,
    body: &str,
    question: Option<&str>,
    verdict: Option<&str>,
) -> RunCompletion {
    if question.is_some() || verdict.is_some() {
        super::record_turn_result(engine, run, verdict, question).await;
    }
    serde_json::from_value(serde_json::json!({
        "status": "succeeded",
        "body": body,
    }))
    .unwrap()
}

async fn jobs(engine: &Engine) -> i64 {
    sqlx::query_scalar("select count(*) from runner_jobs where kind != 'preflight'")
        .fetch_one(&engine.db.pool)
        .await
        .unwrap()
}

/// A failed run leaves the task for a person, blocked: nothing retries on
/// its own, so a broken host cannot burn through the task's runs.
#[tokio::test]
async fn a_failed_run_does_not_start_another() {
    let (directory, engine, workspace, developer) = fixture("no-retry").await;
    let issue = task(&engine, workspace, 1).await;
    let run = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap();
    let failed: RunCompletion = serde_json::from_value(serde_json::json!({
        "status": "failed",
        "error": "No space left on device",
    }))
    .unwrap();
    engine.complete_run(run.id, failed).await.unwrap();

    let live: i64 = sqlx::query_scalar(
        "select count(*) from runs where issue_id = ? and status in ('queued', 'running')",
    )
    .bind(issue)
    .fetch_one(&engine.db.pool)
    .await
    .unwrap();
    assert_eq!(live, 0);
    assert_eq!(
        IssueService::new(&engine.db)
            .get(issue)
            .await
            .unwrap()
            .status,
        "blocked"
    );

    let _ = fs::remove_dir_all(directory);
}

/// Cached input is most of what a run reads, so a stream that reports it
/// must land in `tokens_in` rather than the fresh input alone.
#[tokio::test]
async fn a_run_that_read_from_the_cache_lands_its_input_tokens() {
    let (directory, engine, workspace, developer) = fixture("cache-tokens").await;
    let issue = task(&engine, workspace, 1).await;
    let run = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap();
    fs::create_dir_all(&run.artifact_dir).unwrap();
    fs::write(
            Path::new(&run.artifact_dir).join("agent.jsonl"),
            r#"{"type":"message_end","message":{"usage":{"input":10,"output":4,"cacheRead":500,"cacheWrite":30}}}"#,
        )
        .unwrap();
    let done = engine
        .complete_run(run.id, finished(&engine, run.id, "Done.", None, None).await)
        .await
        .unwrap();
    assert_eq!((done.tokens_in, done.tokens_out), (540, 4));

    let _ = fs::remove_dir_all(directory);
}

/// The runner reports the agent it killed for a cancel as a failure; the run
/// stays cancelled, and the agent's last output names no failure category.
#[tokio::test]
async fn a_cancelled_run_stays_cancelled() {
    let (directory, engine, workspace, developer) = fixture("cancel-stays").await;
    let issue = task(&engine, workspace, 1).await;
    let run = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap();
    engine.cancel_run(run.id).await.unwrap();
    let killed: RunCompletion = serde_json::from_value(serde_json::json!({
        "status": "failed",
        "error": "the agent exited with Some(143).\n{\"delta\":\"the artifact id\"}",
    }))
    .unwrap();
    let after = engine.complete_run(run.id, killed).await.unwrap();
    assert_eq!(after.status, "cancelled");
    assert_eq!(after.error.as_deref(), Some("cancelled by a human"));

    let other = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap();
    let crashed: RunCompletion = serde_json::from_value(serde_json::json!({
        "status": "failed",
        "error": "the agent exited with Some(1).\n{\"delta\":\"the artifact id\"}",
    }))
    .unwrap();
    let after = engine.complete_run(other.id, crashed).await.unwrap();
    assert_eq!(after.status, "failed");
    assert_eq!(after.failure_category.as_deref(), Some("other"));

    let _ = fs::remove_dir_all(directory);
}

/// A turn that changes the work and asks something still leaves its work as
/// the head the reviewer judges next.
#[tokio::test]
async fn a_turn_that_asks_still_publishes_its_work() {
    let (directory, engine, workspace, developer) = fixture("ask-publishes").await;
    let issue = task(&engine, workspace, 1).await;
    let run = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap();
    engine
        .complete_run(
            run.id,
            finished(
                &engine,
                run.id,
                "Fixed the review.",
                Some("Build a menu bar?"),
                None,
            )
            .await,
        )
        .await
        .unwrap();
    let task = IssueService::new(&engine.db).get(issue).await.unwrap();
    assert_eq!(task.status, "blocked");
    assert_eq!(task.current_run_id, Some(run.id));

    let _ = fs::remove_dir_all(directory);
}

/// One model is counted under one name, whatever the harness reported.
#[test]
fn a_reported_model_keeps_its_provider() {
    use super::qualified_model;
    assert_eq!(
        qualified_model("opencode-go/qwen3.8-flash", Some("pi"), "qwen3.8-flash"),
        "opencode-go/qwen3.8-flash"
    );
    assert_eq!(
        qualified_model("sonnet", Some("claude_code"), "claude-sonnet-5-5"),
        "anthropic/claude-sonnet-5-5"
    );
    assert_eq!(
        qualified_model("anthropic/claude-opus-5-5", Some("pi"), "mixed"),
        "mixed"
    );
    assert_eq!(qualified_model("custom", Some("pi"), "custom"), "custom");
}

/// The run limit stops every agent; allowing more runs resets the count
/// and starts the agent the workflow was waiting on.
#[tokio::test]
async fn allowing_more_runs_restarts_the_waiting_agent() {
    let (directory, engine, workspace, developer) = fixture("run-cap").await;
    let issue = task(&engine, workspace, 1).await;
    let earlier = Utc::now() - Duration::seconds(30);
    for _ in 0..hulahoop_core::RUNS_PER_ISSUE {
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,null,?,1,'main','prompt','/tmp','failed','model-x',?)")
                .bind(Uuid::now_v7()).bind(issue).bind(developer).bind(earlier)
                .execute(&engine.db.pool).await.unwrap();
    }
    let task_row = IssueService::new(&engine.db).get(issue).await.unwrap();
    assert_eq!(
        engine.runs_since_cap(&task_row).await.unwrap(),
        hulahoop_core::RUNS_PER_ISSUE
    );
    let refused = engine.start_run(issue, Some(developer), None).await;
    assert!(refused.unwrap_err().to_string().contains("clearRunCap"));

    let task_row = engine.clear_run_cap(issue).await.unwrap();
    // The waiting agent started: its run is the first of the new round.
    assert_eq!(engine.runs_since_cap(&task_row).await.unwrap(), 1);
    let (status,): (String,) = sqlx::query_as(
        "select status from runs where issue_id = ? order by created_at desc limit 1",
    )
    .bind(issue)
    .fetch_one(&engine.db.pool)
    .await
    .unwrap();
    assert_eq!(status, "queued");

    let _ = fs::remove_dir_all(directory);
}

/// Insert `n` earlier runs with a status and failure category.
async fn earlier_runs(
    engine: &Engine,
    issue: Uuid,
    agent: Uuid,
    n: i64,
    status: &str,
    category: Option<&str>,
) {
    let earlier = Utc::now() - Duration::seconds(30);
    for _ in 0..n {
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, failure_category, model, created_at) values (?,?,null,?,1,'main','prompt','/tmp',?,?,'model-x',?)")
                .bind(Uuid::now_v7()).bind(issue).bind(agent).bind(status).bind(category).bind(earlier)
                .execute(&engine.db.pool).await.unwrap();
    }
}

/// Runs lost to the runner do not use up the cap: 11 counted runs and 3
/// runner failures still leave room for a run.
#[tokio::test]
async fn runner_failures_do_not_use_the_run_cap() {
    let (directory, engine, workspace, developer) = fixture("cap-runner").await;
    let issue = task(&engine, workspace, 1).await;
    earlier_runs(&engine, issue, developer, 11, "failed", Some("other")).await;
    earlier_runs(&engine, issue, developer, 3, "failed", Some("runner")).await;
    let row = IssueService::new(&engine.db).get(issue).await.unwrap();
    assert_eq!(engine.runs_since_cap(&row).await.unwrap(), 11);
    engine
        .start_run(issue, Some(developer), None)
        .await
        .expect("a run can start");

    let _ = fs::remove_dir_all(directory);
}

/// A run cancelled by a person does not count; a failed run with no
/// category still does. The refusal says what was left out and why.
#[tokio::test]
async fn cancelled_runs_do_not_use_the_run_cap() {
    let (directory, engine, workspace, developer) = fixture("cap-cancelled").await;
    let issue = task(&engine, workspace, 1).await;
    earlier_runs(&engine, issue, developer, 11, "failed", None).await;
    earlier_runs(&engine, issue, developer, 2, "cancelled", None).await;
    let row = IssueService::new(&engine.db).get(issue).await.unwrap();
    assert_eq!(engine.runs_since_cap(&row).await.unwrap(), 11);

    earlier_runs(&engine, issue, developer, 1, "failed", None).await;
    assert_eq!(engine.runs_since_cap(&row).await.unwrap(), 12);
    let refused = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("clearRunCap"), "{refused}");
    assert!(refused.contains("cancelled by a person"), "{refused}");

    let _ = fs::remove_dir_all(directory);
}

/// A run the reaper declared dead is a runner failure: it leaves the cap
/// and a new run can start.
#[tokio::test]
async fn a_reaped_run_does_not_use_the_run_cap() {
    let (directory, engine, workspace, developer) = fixture("cap-reaped").await;
    let issue = task(&engine, workspace, 1).await;
    let run = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap();
    sqlx::query("update runs set status = 'running', last_heartbeat_at = ? where id = ?")
        .bind(
            (Utc::now() - Duration::seconds(hulahoop_core::HEARTBEAT_DEAD_SECS + 60)).to_rfc3339(),
        )
        .bind(run.id)
        .execute(&engine.db.pool)
        .await
        .unwrap();
    assert_eq!(engine.reap_dead_runs().await.unwrap().len(), 1);
    let row = IssueService::new(&engine.db).get(issue).await.unwrap();
    let (counted, excluded) = (
        engine.runs_since_cap(&row).await.unwrap(),
        engine.runs_excluded_from_cap(&row).await.unwrap(),
    );
    assert_eq!((counted, excluded), (0, (0, 1)));
    engine
        .start_run(issue, Some(developer), None)
        .await
        .expect("a run can start");

    let _ = fs::remove_dir_all(directory);
}

/// A completion the server refused is a runner failure, not `other`, even
/// when its text mentions a provider or a model.
#[tokio::test]
async fn a_refused_completion_is_a_runner_failure() {
    let (directory, engine, workspace, developer) = fixture("cap-refused").await;
    let issue = task(&engine, workspace, 1).await;
    let run = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap();
    engine
        .finish_server_error(issue, developer, "provider model mismatch", run.id)
        .await
        .unwrap();
    let (category,): (Option<String>,) =
        sqlx::query_as("select failure_category from runs where id = ?")
            .bind(run.id)
            .fetch_one(&engine.db.pool)
            .await
            .unwrap();
    assert_eq!(category.as_deref(), Some("runner"));

    let _ = fs::remove_dir_all(directory);
}

/// Repo-less runs need no preflight and take no repository slot: two
/// tasks each have a live run at once, and the issue still holds one.
#[tokio::test]
async fn two_repo_less_tasks_run_at_the_same_time() {
    let (directory, engine, workspace, developer) = fixture("parallel").await;
    let first = task(&engine, workspace, 1).await;
    let second = task(&engine, workspace, 2).await;

    let a = engine
        .start_run(first, Some(developer), None)
        .await
        .unwrap();
    let b = engine
        .start_run(second, Some(developer), None)
        .await
        .unwrap();
    assert_eq!(a.repo_id, None);
    assert_eq!(b.repo_id, None);
    assert_eq!(a.base_revision, None);
    let preflights: i64 =
        sqlx::query_scalar("select count(*) from runner_jobs where kind = 'preflight'")
            .fetch_one(&engine.db.pool)
            .await
            .unwrap();
    assert_eq!(preflights, 0, "a repo-less run probes no repository");
    assert!(
        engine
            .start_run(first, Some(developer), None)
            .await
            .is_err(),
        "one live run per task still holds"
    );

    let _ = fs::remove_dir_all(directory);
}

/// A repo-less turn that records `done` moves the task the way the
/// workflow says, with no pull request and no merge on the way.
#[tokio::test]
async fn a_repo_less_turn_moves_the_task_without_a_merge() {
    let (directory, engine, workspace, developer) = fixture("done").await;
    let issue = task(&engine, workspace, 1).await;
    let run = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap();

    let run = engine
        .complete_run(
            run.id,
            finished(&engine, run.id, "Wrote the report.", None, Some("done")).await,
        )
        .await
        .unwrap();
    assert_eq!(run.status, "succeeded", "no changed files is normal here");

    let task = IssueService::new(&engine.db).get(issue).await.unwrap();
    assert_eq!(task.status, "done");
    assert_eq!(task.pr_number, None);
    assert_eq!(jobs(&engine).await, 0, "no pull request, no checks");
    let summary: Option<Uuid> = sqlx::query_scalar(
        "select run_id from comments where issue_id = ? and author_type = 'agent'",
    )
    .bind(issue)
    .fetch_optional(&engine.db.pool)
    .await
    .unwrap()
    .flatten();
    assert_eq!(summary, Some(run.id), "the summary is the run's output");

    let _ = fs::remove_dir_all(directory);
}

/// A question from a repo-less run blocks the task, as any run's would.
#[tokio::test]
async fn a_repo_less_question_blocks_the_task() {
    let (directory, engine, workspace, developer) = fixture("question").await;
    let issue = task(&engine, workspace, 1).await;
    let run = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap();

    engine
        .complete_run(
            run.id,
            finished(
                &engine,
                run.id,
                "Which quarter?",
                Some("Which quarter?"),
                None,
            )
            .await,
        )
        .await
        .unwrap();

    assert_eq!(
        IssueService::new(&engine.db)
            .get(issue)
            .await
            .unwrap()
            .status,
        "blocked"
    );
    assert_eq!(jobs(&engine).await, 0);

    let _ = fs::remove_dir_all(directory);
}

/// A repo-less run that says nothing produced nothing: still a failure.
#[tokio::test]
async fn a_silent_repo_less_run_fails() {
    let (directory, engine, workspace, developer) = fixture("silent").await;
    let issue = task(&engine, workspace, 1).await;
    let run = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap();

    let run = engine
        .complete_run(run.id, finished(&engine, run.id, "", None, None).await)
        .await
        .unwrap();
    assert_eq!(run.status, "failed");

    let _ = fs::remove_dir_all(directory);
}

/// Merging a repo-less task is only the transition: nothing to merge.
#[tokio::test]
async fn merging_a_repo_less_task_only_closes_it() {
    let (directory, engine, workspace, _) = fixture("merge").await;
    let issue = task(&engine, workspace, 1).await;
    sqlx::query("update issues set status = 'in_review' where id = ?")
        .bind(issue)
        .execute(&engine.db.pool)
        .await
        .unwrap();

    let task = engine.merge_issue(issue).await.unwrap();
    assert_eq!(task.status, "done");
    assert!(task.merged_at.is_some());
    assert_eq!(jobs(&engine).await, 0);

    let _ = fs::remove_dir_all(directory);
}

fn with_plan(body: &str, plan: &str) -> RunCompletion {
    serde_json::from_value(serde_json::json!({
        "status": "succeeded",
        "body": body,
        "plan": plan,
    }))
    .unwrap()
}

/// Every `plan` artifact row on the task: (content, author, is_agent, updated_at).
async fn plans(engine: &Engine, issue: Uuid) -> Vec<(String, String, bool, String)> {
    sqlx::query_as(
        "select content, author, author_is_agent, updated_at from artifacts
              where issue_id = ? and artifact_type = 'plan' order by created_at",
    )
    .bind(issue)
    .fetch_all(&engine.db.pool)
    .await
    .unwrap()
}

async fn comment_bodies(engine: &Engine, issue: Uuid) -> Vec<String> {
    sqlx::query_scalar("select body from comments where issue_id = ? order by rowid")
        .bind(issue)
        .fetch_all(&engine.db.pool)
        .await
        .unwrap()
}

/// A turn that leaves `plan.md` produces one `plan` artifact with the agent
/// as author, and its comment is the short summary plus a link line.
#[tokio::test]
async fn a_planning_turn_stores_one_plan_artifact_and_a_short_comment() {
    let (directory, engine, workspace, developer) = fixture("plan-store").await;
    let issue = task(&engine, workspace, 1).await;
    let run = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap();
    let plan = format!("# Plan\n\n{}", "Use Argon2id. ".repeat(2_000));
    assert!(plan.len() > 20_000);
    let done = engine
        .complete_run(run.id, with_plan("Decided on Argon2id.", &plan))
        .await
        .unwrap();
    assert_eq!(done.status, "succeeded");

    let stored = plans(&engine, issue).await;
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].0, plan, "the plan is stored whole, not cut");
    assert_eq!(stored[0].1, "Developer");
    assert!(stored[0].2, "the author is an agent");

    let comments = comment_bodies(&engine, issue).await;
    let comment = comments
        .iter()
        .find(|body| body.contains("Decided on Argon2id."))
        .expect("the summary is posted");
    assert!(comment.len() < 1_000, "the comment does not hold the plan");
    assert!(comment.contains("Plan:"), "the comment links the artifact");

    let _ = fs::remove_dir_all(directory);
}

/// A second planning turn replaces the content, author and update time of
/// the one plan; it does not add a document.
#[tokio::test]
async fn a_second_plan_replaces_the_first() {
    let (directory, engine, workspace, developer) = fixture("plan-replace").await;
    let issue = task(&engine, workspace, 1).await;
    let first = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap();
    engine
        .complete_run(first.id, with_plan("First.", "plan one"))
        .await
        .unwrap();
    let before = plans(&engine, issue).await;
    assert_eq!(before.len(), 1);

    sqlx::query("update issues set status = 'in_progress' where id = ?")
        .bind(issue)
        .execute(&engine.db.pool)
        .await
        .unwrap();
    time::sleep(StdDuration::from_millis(20)).await;
    let second = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap();
    engine
        .complete_run(second.id, with_plan("Second.", "plan two"))
        .await
        .unwrap();

    let after = plans(&engine, issue).await;
    assert_eq!(after.len(), 1, "one current plan per task");
    assert_eq!(after[0].0, "plan two");
    assert_ne!(after[0].3, before[0].3, "updated_at moves");

    let _ = fs::remove_dir_all(directory);
}

/// A run that did not succeed, or left no plan, or left a blank one, stores nothing.
#[tokio::test]
async fn a_failed_or_planless_run_stores_no_plan() {
    let (directory, engine, workspace, developer) = fixture("plan-none").await;
    let issue = task(&engine, workspace, 1).await;

    let failed = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap();
    let failure: RunCompletion = serde_json::from_value(serde_json::json!({
        "status": "failed", "error": "boom", "plan": "half a plan",
    }))
    .unwrap();
    engine.complete_run(failed.id, failure).await.unwrap();
    assert!(plans(&engine, issue).await.is_empty());

    // The failure blocked the task; resuming it runs the agent again.
    engine.resume_issue(issue, "").await.unwrap();
    let planless = crate::services::RunService::new(&engine.db)
        .live_on(issue)
        .await
        .unwrap()
        .expect("resuming started the agent again");
    engine
        .complete_run(
            planless.id,
            finished(&engine, planless.id, "Did it.", None, Some("done")).await,
        )
        .await
        .unwrap();
    assert!(plans(&engine, issue).await.is_empty());

    let blank = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap();
    super::record_turn_result(&engine, blank.id, Some("done"), None).await;
    engine
        .complete_run(blank.id, with_plan("Did it.", "  \n "))
        .await
        .unwrap();
    assert!(plans(&engine, issue).await.is_empty());

    let _ = fs::remove_dir_all(directory);
}

/// A failed later turn leaves the earlier plan alone.
#[tokio::test]
async fn a_failed_run_keeps_the_existing_plan() {
    let (directory, engine, workspace, developer) = fixture("plan-keep").await;
    let issue = task(&engine, workspace, 1).await;
    let first = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap();
    engine
        .complete_run(first.id, with_plan("Planned.", "the plan"))
        .await
        .unwrap();
    let second = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap();
    let failure: RunCompletion = serde_json::from_value(serde_json::json!({
        "status": "failed", "error": "boom", "plan": "a worse plan",
    }))
    .unwrap();
    engine.complete_run(second.id, failure).await.unwrap();
    let stored = plans(&engine, issue).await;
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].0, "the plan");

    let _ = fs::remove_dir_all(directory);
}

/// A turn whose only output is the plan did work; it is not marked failed.
#[tokio::test]
async fn a_plan_only_turn_is_not_failed() {
    let (directory, engine, workspace, developer) = fixture("plan-only").await;
    let issue = task(&engine, workspace, 1).await;
    let run = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap();
    let done = engine
        .complete_run(run.id, with_plan("", "the whole plan"))
        .await
        .unwrap();
    assert_eq!(done.status, "succeeded", "error: {:?}", done.error);
    assert_eq!(plans(&engine, issue).await.len(), 1);

    let _ = fs::remove_dir_all(directory);
}

/// A turn that asks a question still succeeded, so its plan is kept.
#[tokio::test]
async fn a_turn_that_asks_still_stores_its_plan() {
    let (directory, engine, workspace, developer) = fixture("plan-ask").await;
    let issue = task(&engine, workspace, 1).await;
    let run = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap();
    super::record_turn_result(&engine, run.id, None, Some("Argon2id or PBKDF2?")).await;
    engine
        .complete_run(run.id, with_plan("Need a decision.", "the plan"))
        .await
        .unwrap();
    assert_eq!(plans(&engine, issue).await.len(), 1);

    let _ = fs::remove_dir_all(directory);
}

/// A review judges the plan; a `plan.md` it leaves does not replace it.
#[tokio::test]
async fn a_review_does_not_replace_the_plan() {
    let (directory, engine, workspace, developer) = fixture("plan-review").await;
    let issue = task(&engine, workspace, 1).await;
    let first = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap();
    super::record_turn_result(&engine, first.id, Some("done"), None).await;
    engine
        .complete_run(first.id, with_plan("Planned.", "the plan"))
        .await
        .unwrap();
    let review = engine
        .start_run(issue, Some(developer), None)
        .await
        .unwrap();
    super::record_turn_result(&engine, review.id, Some("approved"), None).await;
    engine
        .complete_run(review.id, with_plan("Looks fine.", "a reviewer's rewrite"))
        .await
        .unwrap();
    let stored = plans(&engine, issue).await;
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].0, "the plan");

    let _ = fs::remove_dir_all(directory);
}

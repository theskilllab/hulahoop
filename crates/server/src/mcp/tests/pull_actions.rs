//! The person tools for a task's pull request: `rerun_failed_checks` and
//! `update_branch` act as the app's buttons do, through the same engine
//! methods, and a routine's Lumi is refused both (they are asked-only).

use crate::mcp::effects::ASKED_ONLY;
use crate::mcp::lumi_caller::{LumiAsk, Origin};
use crate::mcp::tools::{self, Kind};
use crate::mcp::{run_call, Caller, Touched};
use crate::pulls::tests::fake_upkeep::{updated, workflow_run};
use crate::pulls::tests::{pull_json, world, World, GOOD};
use serde_json::{json, Value};
use uuid::Uuid;

const HEAD: &str = "sha1";

/// Open #1 linked to WID-1 in review, CI failed on its head in Actions run
/// 11, two commits behind main; synced with a token.
async fn linked() -> (World, Uuid) {
    let world = world().await;
    {
        let mut fake = world.fake.lock().unwrap();
        fake.pulls = vec![pull_json(1, "hulahoop-dev[bot]", HEAD)];
        fake.checks.insert(
            HEAD.into(),
            vec![json!({ "name": "ci", "status": "completed", "conclusion": "failure" })],
        );
        fake.upkeep.workflow_runs.insert(
            HEAD.into(),
            vec![workflow_run(11, HEAD, "completed", Some("failure"))],
        );
        fake.upkeep.behind.insert(HEAD.into(), 2);
    }
    let issue = world.task("in_review", 1).await;
    world.engine.set_github_token(GOOD).await.unwrap();
    world.engine.sync_pull_requests(None).await.unwrap();
    (world, issue)
}

async fn user(world: &World) -> Uuid {
    world.engine.db.local_user_id().await.unwrap()
}

/// `run_call` as `handle` makes it, after the tool is found and its
/// arguments are validated.
async fn call(world: &World, caller: &Caller, name: &str, task: Uuid) -> anyhow::Result<Value> {
    let tool =
        tools::find(Kind::Person, name, false).unwrap_or_else(|| panic!("{name} is a person tool"));
    let arguments = json!({ "task": task.to_string() });
    let args = tools::validate(tool, Some(&arguments)).unwrap();
    let mut touched = Touched::default();
    run_call(&world.engine, caller, name, &args, &mut touched).await
}

async fn person(world: &World) -> Caller {
    Caller::Person {
        user: user(world).await,
    }
}

async fn routine(world: &World) -> Caller {
    Caller::Lumi {
        user: user(world).await,
        ask: LumiAsk {
            job: Uuid::now_v7(),
            workspace: world.workspace,
            origin: Origin::Routine,
        },
    }
}

#[tokio::test]
async fn rerun_failed_checks_reruns_through_the_engine_and_answers_the_row() {
    let (world, issue) = linked().await;
    let caller = person(&world).await;
    let result = call(&world, &caller, "rerun_failed_checks", issue)
        .await
        .unwrap();
    assert_eq!(
        result,
        json!({
            "key": "WID-1",
            "pull_request": {
                "number": 1,
                "url": "https://github.com/acme/widgets/pull/1",
                "head": HEAD,
                "ci": "running",
                "behind_by": 2,
            }
        })
    );
    assert_eq!(world.fake.lock().unwrap().upkeep.reruns, vec![11]);
}

#[tokio::test]
async fn update_branch_updates_through_the_engine_and_answers_the_row() {
    let (world, issue) = linked().await;
    let caller = person(&world).await;
    let result = call(&world, &caller, "update_branch", issue).await.unwrap();
    assert_eq!(result["key"], "WID-1");
    assert_eq!(result["pull_request"]["head"], updated(HEAD));
    assert_eq!(result["pull_request"]["behind_by"], 0);
    assert_eq!(world.fake.lock().unwrap().upkeep.updates.len(), 1);
}

#[tokio::test]
async fn a_task_without_a_pull_request_is_refused_by_both() {
    let world = world().await;
    let issue = world.task("in_progress", 0).await;
    sqlx::query("update issues set pr_number = null where id = ?")
        .bind(issue)
        .execute(&world.engine.db.pool)
        .await
        .unwrap();
    let caller = person(&world).await;
    for tool in ["rerun_failed_checks", "update_branch"] {
        let error = call(&world, &caller, tool, issue).await.unwrap_err();
        assert_eq!(format!("{error:#}"), "WID-1 has no pull request", "{tool}");
    }
}

/// Done when 7: a routine's Lumi is refused both before anything reaches
/// GitHub.
#[tokio::test]
async fn a_routine_is_refused_both() {
    let (world, issue) = linked().await;
    let caller = routine(&world).await;
    for tool in ["rerun_failed_checks", "update_branch"] {
        let error = call(&world, &caller, tool, issue).await.unwrap_err();
        assert_eq!(format!("{error:#}"), ASKED_ONLY, "{tool}");
    }
    let fake = world.fake.lock().unwrap();
    assert!(fake.upkeep.reruns.is_empty());
    assert_eq!(fake.upkeep.update_asks, 0);
}

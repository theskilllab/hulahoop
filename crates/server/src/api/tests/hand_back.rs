//! The routes a runner hands a refreshed login back through, and what a
//! claim records for them to check against.

use super::{
    build_job_spec, build_run_spec, refreshed_job_credential, refreshed_run_credential, ApiState,
    RefreshedCredential,
};
use crate::connectors;
use crate::db::Db;
use crate::engine::Engine;
use crate::model::{Run, RunnerJob};
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::Json;
use chrono::{Duration, Utc};
use hulahoop_core::runspec::OWN_QUESTION_NOTE;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::{env, fs};
use uuid::Uuid;

const HOUR_MS: i64 = 60 * 60 * 1000;

pub(super) fn login(access: &str, hours: i64) -> Value {
    json!({"type": "oauth", "access": access, "refresh": format!("{access}-r"),
               "expires": Utc::now().timestamp_millis() + hours * HOUR_MS})
}

pub(super) struct Fixture {
    pub(super) state: Arc<ApiState>,
    pub(super) directory: PathBuf,
    workspace: Uuid,
    repo: Uuid,
}

pub(super) async fn fixture() -> Fixture {
    let directory = env::temp_dir().join(format!("hulahoop-handback-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, repo) = (Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now() - Duration::seconds(3);
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?, 'Back',?)")
        .bind(project)
        .bind(workspace)
        .bind(now)
        .execute(&db.pool)
        .await
        .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?, 'repo','/tmp/repo','1',?)")
            .bind(repo).bind(project).bind(now).execute(&db.pool).await.unwrap();
    let mut engine = Engine::new(db);
    engine.pi_bin = directory.join("no-pi");
    let state = Arc::new(ApiState {
        engine: Arc::new(engine),
        token: "runner-token".into(),
        runner_id_default: "runner".into(),
    });
    Fixture {
        state,
        directory,
        workspace,
        repo,
    }
}

fn headers() -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert("authorization", "Bearer runner-token".parse().unwrap());
    headers
}

/// A running run of a Pi agent on `model`, queued with `chosen` as the
/// agent's connector.
pub(super) async fn running_run(fixture: &Fixture, model: &str, chosen: Option<&str>) -> Uuid {
    let pool = &fixture.state.engine.db.pool;
    let (agent, issue, run) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now() - Duration::seconds(3);
    let number: i64 = sqlx::query_scalar("select count(*) + 1 from issues")
        .fetch_one(pool)
        .await
        .unwrap();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,null,null,?,?,'Task','in_progress',?,?)")
            .bind(issue).bind(fixture.workspace).bind(format!("HB-{number}")).bind(number).bind(now).bind(now)
            .execute(pool).await.unwrap();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, connector, created_at, updated_at) values (?,?,?,'pi',?,?,?,?)")
            .bind(agent).bind(fixture.workspace).bind(format!("agent-{number}")).bind(model).bind(chosen).bind(now).bind(now)
            .execute(pool).await.unwrap();
    let artifacts = fixture.directory.join(run.to_string());
    fs::create_dir_all(&artifacts).unwrap();
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, connector_id, chosen_connector, created_at) values (?,?,null,?,1,'','prompt',?,'running',?,?,?,?)")
            .bind(run).bind(issue).bind(agent)
            .bind(artifacts.to_string_lossy().to_string()).bind(model).bind(chosen).bind(chosen).bind(now)
            .execute(pool).await.unwrap();
    run
}

pub(super) async fn claim(fixture: &Fixture, run_id: Uuid) -> (Value, Run) {
    let pool = &fixture.state.engine.db.pool;
    let run: Run = sqlx::query_as("select * from runs where id = ?")
        .bind(run_id)
        .fetch_one(pool)
        .await
        .unwrap();
    let spec = build_run_spec(&fixture.state.engine, &run).await.unwrap();
    let run: Run = sqlx::query_as("select * from runs where id = ?")
        .bind(run_id)
        .fetch_one(pool)
        .await
        .unwrap();
    (spec, run)
}

async fn hand_back_run(fixture: &Fixture, run: Uuid, body: Value) -> bool {
    let body: RefreshedCredential = serde_json::from_value(body).unwrap();
    let Json(answer) = refreshed_run_credential(
        State(fixture.state.clone()),
        headers(),
        Path(run),
        Json(body),
    )
    .await
    .unwrap_or_else(|_| panic!("the route refused the request"));
    answer["stored"].as_bool().unwrap()
}

pub(super) async fn stored_access(fixture: &Fixture) -> Value {
    let entry = connectors::entry("codex-sub").unwrap();
    let secrets = fixture.state.engine.secrets(entry).await.unwrap().unwrap();
    serde_json::from_str::<Value>(&secrets.oauth.unwrap()).unwrap()["access"].clone()
}

/// The agent that asked a question is told the answer is its own, so it
/// carries on from where it stopped. Any other agent gets the pair alone.
#[tokio::test]
async fn the_agent_that_asked_is_told_the_answer_is_its_own() {
    let fixture = fixture().await;
    let engine = &fixture.state.engine;
    let pool = &engine.db.pool;
    engine.set_agent_key("opencode-go", "k").await.unwrap();
    let asker = running_run(&fixture, "opencode-go/model-x", None).await;
    let other = running_run(&fixture, "opencode-go/model-x", None).await;
    for (reader, expects_note) in [(asker, true), (other, false)] {
        let (issue,): (Uuid,) = sqlx::query_as("select issue_id from runs where id = ?")
            .bind(reader)
            .fetch_one(pool)
            .await
            .unwrap();
        engine
            .comment_on_run(
                issue,
                hulahoop_core::AuthorType::Agent,
                None,
                "Is a larger diff acceptable?",
                true,
                Some(asker),
            )
            .await
            .unwrap();
        engine
            .comment(
                issue,
                hulahoop_core::AuthorType::Human,
                None,
                "ok for now",
                false,
            )
            .await
            .unwrap();
        let (spec, _) = claim(&fixture, reader).await;
        let input: Value = serde_json::from_str(
            &fs::read_to_string(spec["input_path"].as_str().unwrap()).unwrap(),
        )
        .unwrap();
        let pair = &input["blocked_answer"];
        assert_eq!(pair["question"], "Is a larger diff acceptable?", "{input}");
        assert_eq!(pair["answer"], "ok for now");
        if expects_note {
            assert_eq!(pair["note"], OWN_QUESTION_NOTE);
        } else {
            assert!(pair.get("note").is_none(), "{pair}");
        }
    }
}

/// A running run hands back only the login it was issued: the same
/// connector and the same row, and only while it runs.
#[tokio::test]
async fn a_run_hands_back_only_the_login_it_was_issued() {
    let fixture = fixture().await;
    let engine = &fixture.state.engine;
    engine
        .set_agent_oauth("codex-sub", &login("given", 5), "signed in")
        .await
        .unwrap();
    engine
        .set_agent_key("opencode-go", "ocg-key")
        .await
        .unwrap();
    let run = running_run(&fixture, "openai-codex/gpt-5.1-codex", None).await;
    let (spec, recorded) = claim(&fixture, run).await;
    let refresh = &spec["credential"]["refresh"];
    assert_eq!(refresh["connector"], "codex-sub");
    assert_eq!(recorded.connector_id.as_deref(), Some("codex-sub"));
    let row = refresh["row"].clone();

    // Another connector, or another row of this one, is not what it was given.
    let other_row = json!(Uuid::now_v7());
    assert!(
        !hand_back_run(
            &fixture,
            run,
            json!({"connector": "opencode-go", "row": row, "entry": login("x", 6)})
        )
        .await
    );
    assert!(
        !hand_back_run(
            &fixture,
            run,
            json!({"connector": "codex-sub", "row": other_row, "entry": login("x", 6)})
        )
        .await
    );
    assert_eq!(stored_access(&fixture).await, "given");

    assert!(
        hand_back_run(
            &fixture,
            run,
            json!({"connector": "codex-sub", "row": row, "entry": login("refreshed", 6)})
        )
        .await
    );
    assert_eq!(stored_access(&fixture).await, "refreshed");

    // Finished runs hand back nothing.
    sqlx::query("update runs set status = 'succeeded' where id = ?")
        .bind(run)
        .execute(&engine.db.pool)
        .await
        .unwrap();
    assert!(
        !hand_back_run(
            &fixture,
            run,
            json!({"connector": "codex-sub", "row": row, "entry": login("late", 7)})
        )
        .await
    );
    assert_eq!(stored_access(&fixture).await, "refreshed");

    // A wrong token is refused outright.
    let body: RefreshedCredential = serde_json::from_value(
        json!({"connector": "codex-sub", "row": row, "entry": login("x", 6)}),
    )
    .unwrap();
    assert!(refreshed_run_credential(
        State(fixture.state.clone()),
        HeaderMap::new(),
        Path(run),
        Json(body)
    )
    .await
    .is_err());
    let _ = fs::remove_dir_all(&fixture.directory);
}

/// A Claude Code run that fell back to the host login counts against no
/// connector, and a re-claim still resolves the agent's own choice. A Pi run
/// has no host login to fall back to: its claim is refused.
#[tokio::test]
async fn a_host_login_run_records_no_connector_and_keeps_the_choice() {
    let fixture = fixture().await;
    let engine = &fixture.state.engine;
    engine
        .set_agent_key("opencode-go", "ocg-key")
        .await
        .unwrap();
    let run = running_run(&fixture, "sonnet", Some("opencode-go")).await;
    sqlx::query(
        "update agents set adapter = 'claude_code' where id = (select agent_id from runs where id = ?)",
    )
    .bind(run)
    .execute(&engine.db.pool)
    .await
    .unwrap();
    let (spec, recorded) = claim(&fixture, run).await;
    assert_eq!(recorded.credential_source.as_deref(), Some("host login"));
    assert_eq!(recorded.connector_id, None);
    assert_eq!(recorded.chosen_connector.as_deref(), Some("opencode-go"));
    assert!(spec["credential"]["refresh"].is_null());
    let (_, again) = claim(&fixture, run).await;
    assert_eq!(again.connector_id, None);
    assert_eq!(again.billing_source.as_deref(), Some("unknown"));

    let pi = running_run(&fixture, "anthropic/claude-sonnet-4-5", Some("opencode-go")).await;
    let run: Run = sqlx::query_as("select * from runs where id = ?")
        .bind(pi)
        .fetch_one(&engine.db.pool)
        .await
        .unwrap();
    let refused = build_run_spec(engine, &run).await.unwrap_err().to_string();
    assert!(
        refused.contains("no Claude subscription or Claude API key is connected"),
        "{refused}"
    );

    // The agent's choice serves this one and is what it records.
    let run = running_run(&fixture, "opencode-go/glm-5", Some("opencode-go")).await;
    let (_, recorded) = claim(&fixture, run).await;
    assert_eq!(recorded.connector_id.as_deref(), Some("opencode-go"));
    let _ = fs::remove_dir_all(&fixture.directory);
}

pub(super) async fn job(fixture: &Fixture, kind: &str, payload: Value) -> RunnerJob {
    let pool = &fixture.state.engine.db.pool;
    let id = Uuid::now_v7();
    sqlx::query("insert into runner_jobs (id, repo_id, kind, payload, status, created_at) values (?,?,?,?,'running',?)")
            .bind(id).bind(fixture.repo).bind(kind).bind(payload.to_string()).bind(Utc::now())
            .execute(pool).await.unwrap();
    sqlx::query_as("select * from runner_jobs where id = ?")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn hand_back_job(fixture: &Fixture, job: Uuid, body: Value) -> Result<bool, ()> {
    let body: RefreshedCredential = serde_json::from_value(body).unwrap();
    refreshed_job_credential(
        State(fixture.state.clone()),
        headers(),
        Path(job),
        Json(body),
    )
    .await
    .map(|Json(answer)| answer["stored"].as_bool().unwrap())
    .map_err(|_| ())
}

/// Lumi resolves its credential from the model it asks with, and hands
/// back on a run's terms; no other kind of job hands back at all.
#[tokio::test]
async fn a_lumi_job_gets_its_models_login_and_hands_back_only_that() {
    let fixture = fixture().await;
    let engine = &fixture.state.engine;
    engine
        .set_agent_oauth("codex-sub", &login("given", 5), "signed in")
        .await
        .unwrap();
    engine
        .set_agent_key("opencode-go", "ocg-key")
        .await
        .unwrap();

    let codex = job(
        &fixture,
        "lumi",
        json!({"adapter": "pi", "model": "openai-codex/gpt-5.1-codex", "message": "hi"}),
    )
    .await;
    let spec = build_job_spec(engine, &codex).await.unwrap();
    let files = spec["credential"]["files"].as_array().unwrap();
    let auth: Value = serde_json::from_str(files[0][1].as_str().unwrap()).unwrap();
    assert_eq!(
        auth["openai-codex"]["access"], "given",
        "the model's provider decides"
    );
    let row = spec["credential"]["refresh"]["row"].clone();

    let opencode = job(
        &fixture,
        "lumi",
        json!({"adapter": "pi", "model": "opencode-go/glm-5", "message": "hi"}),
    )
    .await;
    let spec = build_job_spec(engine, &opencode).await.unwrap();
    let auth: Value =
        serde_json::from_str(spec["credential"]["files"][0][1].as_str().unwrap()).unwrap();
    assert_eq!(
        auth,
        json!({"opencode-go": {"type": "api_key", "key": "ocg-key"}})
    );
    // Given nothing to refresh, it hands back nothing.
    assert_eq!(
        hand_back_job(
            &fixture,
            opencode.id,
            json!({"connector": "codex-sub", "row": row, "entry": login("x", 6)})
        )
        .await,
        Ok(false)
    );

    assert_eq!(
        hand_back_job(
            &fixture,
            codex.id,
            json!({"connector": "codex-sub", "row": row, "entry": login("refreshed", 6)})
        )
        .await,
        Ok(true)
    );
    assert_eq!(stored_access(&fixture).await, "refreshed");
    sqlx::query("update runner_jobs set status = 'succeeded' where id = ?")
        .bind(codex.id)
        .execute(&engine.db.pool)
        .await
        .unwrap();
    assert_eq!(
        hand_back_job(
            &fixture,
            codex.id,
            json!({"connector": "codex-sub", "row": row, "entry": login("late", 7)})
        )
        .await,
        Ok(false)
    );

    let fetch = job(&fixture, "fetch", json!({})).await;
    assert!(hand_back_job(
        &fixture,
        fetch.id,
        json!({"connector": "codex-sub", "row": row, "entry": login("x", 6)})
    )
    .await
    .is_err());
    let _ = fs::remove_dir_all(&fixture.directory);
}

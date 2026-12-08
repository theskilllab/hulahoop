//! `/internal/{runs|jobs}/{id}/credential/sync`: a live run hands the server
//! the sign-in its harness refreshed and takes the one another run stored,
//! told apart by the connector row's `login_version`.

use super::hand_back::{claim, fixture, job, login, running_run, stored_access, Fixture};
use super::{build_job_spec, router};
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::{fs, io};
use tokio::net::TcpListener;
use tracing::{subscriber, Level};
use uuid::Uuid;

const CODEX: &str = "openai-codex/gpt-5.1-codex";

/// Serves the fixture's API on a free port and returns its base URL.
async fn serve(fixture: &Fixture) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let state = fixture.state.clone();
    tokio::spawn(async move {
        let _ = axum::serve(listener, router(state)).await;
    });
    base
}

async fn post(base: &str, path: &str, token: &str, body: Value) -> (u16, Value) {
    let response = reqwest::Client::new()
        .post(format!("{base}{path}"))
        .header("authorization", format!("Bearer {token}"))
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

/// One sync for run `run`, answered with 200.
async fn sync(base: &str, run: Uuid, body: Value) -> Value {
    let (status, reply) = post(
        base,
        &format!("/internal/runs/{run}/credential/sync"),
        "runner-token",
        body,
    )
    .await;
    assert_eq!(status, 200, "{reply}");
    reply
}

fn refused() -> Value {
    json!({"stored": false, "version": null, "entry": null})
}

/// The login file's entry and the descriptor a claim handed out.
fn given(spec: &Value) -> (Value, Value) {
    let refresh = spec["credential"]["refresh"].clone();
    let file: Value =
        serde_json::from_str(spec["credential"]["files"][0][1].as_str().unwrap()).unwrap();
    (file["openai-codex"].clone(), refresh)
}

/// Two live runs on one sign-in: the one whose harness refreshed hands it
/// over, the other takes it on its next sync, and once both hold the
/// current version a sync carries no sign-in at all.
#[tokio::test]
async fn a_refresh_one_run_hands_over_reaches_the_other() {
    let fixture = fixture().await;
    let engine = &fixture.state.engine;
    engine
        .set_agent_oauth("codex-sub", &login("given", 5), "signed in")
        .await
        .unwrap();
    let (first, second) = (
        running_run(&fixture, CODEX, None).await,
        running_run(&fixture, CODEX, None).await,
    );
    let (spec, _) = claim(&fixture, first).await;
    let (_, refresh) = given(&spec);
    let issued = refresh["version"]
        .as_i64()
        .expect("the descriptor carries the row's login_version");
    claim(&fixture, second).await;
    let base = serve(&fixture).await;
    let body = |version: i64, entry: Value| {
        json!({"connector": "codex-sub", "row": refresh["row"], "version": version,
               "entry": entry})
    };

    let quiet = sync(&base, second, body(issued, Value::Null)).await;
    assert_eq!(
        quiet,
        json!({"stored": false, "version": issued, "entry": null})
    );

    let handed = sync(&base, first, body(issued, login("refreshed", 6))).await;
    assert_eq!(handed["stored"], true, "{handed}");
    assert_eq!(handed["version"], issued + 1);
    assert_eq!(stored_access(&fixture).await, "refreshed");

    let taken = sync(&base, second, body(issued, Value::Null)).await;
    assert_eq!(taken["stored"], false);
    assert_eq!(taken["version"], issued + 1);
    assert_eq!(taken["entry"]["access"], "refreshed", "{taken}");
    assert_eq!(taken["entry"]["refresh"], "refreshed-r");

    let settled = sync(&base, second, body(issued + 1, Value::Null)).await;
    assert_eq!(
        settled,
        json!({"stored": false, "version": issued + 1, "entry": null})
    );

    // Two refreshes at once: the older one is not stored, and its run is
    // given the newer one back.
    let older = sync(&base, second, body(issued + 1, login("older", 5))).await;
    assert_eq!(older["stored"], false);
    assert_eq!(older["version"], issued + 1);
    assert_eq!(stored_access(&fixture).await, "refreshed");
    let _ = fs::remove_dir_all(&fixture.directory);
}

/// A sync is answered only for the login its owner was issued, while it
/// runs, and only with the server's token; a new sign-in leaves the old
/// login's runs nothing to take.
#[tokio::test]
async fn a_sync_is_answered_only_for_the_login_a_live_run_was_issued() {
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
    let run = running_run(&fixture, CODEX, None).await;
    let (spec, _) = claim(&fixture, run).await;
    let (_, refresh) = given(&spec);
    let version = refresh["version"].as_i64().unwrap();
    let base = serve(&fixture).await;
    let body = |connector: &str, row: Value| {
        json!({"connector": connector, "row": row, "version": version,
               "entry": login("stray", 6)})
    };

    let other_row = json!(Uuid::now_v7());
    assert_eq!(
        sync(&base, run, body("codex-sub", other_row.clone())).await,
        refused()
    );
    assert_eq!(
        sync(&base, run, body("opencode-go", refresh["row"].clone())).await,
        refused()
    );
    let (status, _) = post(
        &base,
        &format!("/internal/runs/{run}/credential/sync"),
        "wrong-token",
        body("codex-sub", refresh["row"].clone()),
    )
    .await;
    assert!(status >= 400, "a wrong token is refused: {status}");
    assert_eq!(stored_access(&fixture).await, "given");

    // A new sign-in is a new row: the run's login is not it.
    engine
        .set_agent_oauth("codex-sub", &login("signed-in-again", 5), "signed in")
        .await
        .unwrap();
    let mut quiet = body("codex-sub", refresh["row"].clone());
    quiet["entry"] = Value::Null;
    assert_eq!(sync(&base, run, quiet).await, refused());
    assert_eq!(stored_access(&fixture).await, "signed-in-again");

    let (spec, _) = claim(&fixture, run).await;
    let (_, refresh) = given(&spec);
    sqlx::query("update runs set status = 'succeeded' where id = ?")
        .bind(run)
        .execute(&engine.db.pool)
        .await
        .unwrap();
    let late = json!({"connector": "codex-sub", "row": refresh["row"],
                      "version": refresh["version"], "entry": login("late", 7)});
    assert_eq!(sync(&base, run, late).await, refused());
    assert_eq!(stored_access(&fixture).await, "signed-in-again");
    let _ = fs::remove_dir_all(&fixture.directory);
}

/// A run claimed after another run handed a refresh over starts with the
/// refreshed sign-in and its version, not with the one the others started on.
#[tokio::test]
async fn a_run_started_after_a_refresh_starts_with_it() {
    let fixture = fixture().await;
    let engine = &fixture.state.engine;
    engine
        .set_agent_oauth("codex-sub", &login("given", 5), "signed in")
        .await
        .unwrap();
    let first = running_run(&fixture, CODEX, None).await;
    let (spec, _) = claim(&fixture, first).await;
    let (entry, refresh) = given(&spec);
    assert_eq!(entry["access"], "given");
    let version = refresh["version"].as_i64().unwrap();
    let base = serve(&fixture).await;
    let handed = sync(
        &base,
        first,
        json!({"connector": "codex-sub", "row": refresh["row"], "version": version,
               "entry": login("refreshed", 6)}),
    )
    .await;
    assert_eq!(handed["stored"], true, "{handed}");

    let later = running_run(&fixture, CODEX, None).await;
    let (spec, _) = claim(&fixture, later).await;
    let (entry, refresh) = given(&spec);
    assert_eq!(entry["access"], "refreshed");
    assert_eq!(entry["refresh"], "refreshed-r");
    assert_eq!(refresh["version"], version + 1);
    let _ = fs::remove_dir_all(&fixture.directory);
}

/// A Lumi job syncs on a run's terms; no other kind of job syncs at all.
#[tokio::test]
async fn a_lumi_job_syncs_and_no_other_job_does() {
    let fixture = fixture().await;
    let engine = &fixture.state.engine;
    engine
        .set_agent_oauth("codex-sub", &login("given", 5), "signed in")
        .await
        .unwrap();
    let lumi = job(
        &fixture,
        "lumi",
        json!({"adapter": "pi", "model": CODEX, "message": "hi"}),
    )
    .await;
    let spec = build_job_spec(engine, &lumi).await.unwrap();
    let refresh = spec["credential"]["refresh"].clone();
    let base = serve(&fixture).await;
    let body = json!({"connector": "codex-sub", "row": refresh["row"],
                      "version": refresh["version"], "entry": login("refreshed", 6)});
    let (status, reply) = post(
        &base,
        &format!("/internal/jobs/{}/credential/sync", lumi.id),
        "runner-token",
        body.clone(),
    )
    .await;
    assert_eq!(status, 200, "{reply}");
    assert_eq!(reply["stored"], true, "{reply}");
    assert_eq!(stored_access(&fixture).await, "refreshed");

    let fetch = job(&fixture, "fetch", json!({})).await;
    let (status, _) = post(
        &base,
        &format!("/internal/jobs/{}/credential/sync", fetch.id),
        "runner-token",
        body,
    )
    .await;
    assert!(status >= 400, "a fetch job has no login to sync: {status}");
    let _ = fs::remove_dir_all(&fixture.directory);
}

#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Every file under `directory` that holds `needle`.
fn files_holding(directory: &Path, needle: &str) -> Vec<String> {
    let mut found = Vec::new();
    for item in fs::read_dir(directory).into_iter().flatten().flatten() {
        let path = item.path();
        if path.is_dir() {
            found.extend(files_holding(&path, needle));
        } else if fs::read(&path)
            .is_ok_and(|bytes| String::from_utf8_lossy(&bytes).contains(needle))
        {
            found.push(path.display().to_string());
        }
    }
    found
}

/// A sync that stores a refresh, one that hands it to another run, and that
/// run failing on an expired session leave no token in the server's log, its
/// database, its run events or its comments.
#[tokio::test]
async fn no_sign_in_reaches_a_log_an_event_or_a_comment() {
    let captured = Captured::default();
    let writer = captured.clone();
    let _guard = subscriber::set_default(
        tracing_subscriber::fmt()
            .with_max_level(Level::TRACE)
            .with_writer(move || writer.clone())
            .finish(),
    );
    let fixture = fixture().await;
    let engine = &fixture.state.engine;
    let given_access = format!("given-access-{}", Uuid::now_v7().simple());
    let fresh_access = format!("fresh-access-{}", Uuid::now_v7().simple());
    engine
        .set_agent_oauth("codex-sub", &login(&given_access, 5), "signed in")
        .await
        .unwrap();
    let (first, second) = (
        running_run(&fixture, CODEX, None).await,
        running_run(&fixture, CODEX, None).await,
    );
    let (spec, _) = claim(&fixture, first).await;
    claim(&fixture, second).await;
    let (_, refresh) = given(&spec);
    let base = serve(&fixture).await;
    let body = |entry: Value| {
        json!({"connector": "codex-sub", "row": refresh["row"],
               "version": refresh["version"], "entry": entry})
    };
    let handed = sync(&base, first, body(login(&fresh_access, 6))).await;
    assert_eq!(handed["stored"], true, "{handed}");
    let taken = sync(&base, second, body(Value::Null)).await;
    assert_eq!(taken["entry"]["access"], fresh_access.as_str());
    let (status, reply) = post(
        &base,
        &format!("/internal/runs/{second}/complete"),
        "runner-token",
        json!({"status": "failed", "session_expired": true,
               "error": "Failed to authenticate: OAuth session expired and could not be refreshed"}),
    )
    .await;
    assert!(status < 300, "{status} {reply}");

    let log = String::from_utf8_lossy(&captured.0.lock().unwrap()).to_string();
    for token in [
        given_access.clone(),
        format!("{given_access}-r"),
        fresh_access.clone(),
        format!("{fresh_access}-r"),
    ] {
        assert!(!log.contains(&token), "the log holds a sign-in");
        assert!(
            files_holding(&fixture.directory, &token).is_empty(),
            "a file under the data directory holds a sign-in: {:?}",
            files_holding(&fixture.directory, &token)
        );
        let texts: Vec<(String,)> = sqlx::query_as(
            "select coalesce(body, '') from comments
             union all select coalesce(error, '') || coalesce(summary, '') from runs
             union all select coalesce(payload, '') from run_events",
        )
        .fetch_all(&engine.db.pool)
        .await
        .unwrap();
        assert!(
            texts.iter().all(|(text,)| !text.contains(&token)),
            "a comment, a run or an event holds a sign-in"
        );
    }
    let _ = fs::remove_dir_all(&fixture.directory);
}

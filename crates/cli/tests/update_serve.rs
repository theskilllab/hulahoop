//! `hulahoop update` against a real `hulahoop serve` on a data directory of
//! its own: a running run keeps the update out, names its task, and nothing
//! is installed.
//!
//! The run is written with `sqlx` after the server is up, because a server
//! ends every run it finds running when it starts. Its heartbeat is now, and
//! the test ends well within the 30 s after which a silent run is reaped.

#[path = "support/signing.rs"]
mod signing;

use hulahoop_core::contract;
use serde_json::Value;
use signing::Signer;
use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection};
use sqlx::types::chrono::Utc;
use sqlx::Connection;
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use std::{env, fs, process, thread};
use uuid::Uuid;

const KEY: &str = "UPS-1";
const TITLE: &str = "Hold the update";

fn temp_dir(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = env::temp_dir().join(format!(
        "hulahoop-update-serve-{tag}-{}-{}",
        process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a free port");
    listener.local_addr().unwrap().port()
}

/// A `hulahoop serve` on `data`, killed by its handle when dropped.
struct Served {
    child: Child,
}

impl Served {
    fn start(data: &Path) -> Served {
        let child = Command::new(env!("CARGO_BIN_EXE_hulahoop"))
            .arg("serve")
            .arg("--data-dir")
            .arg(data)
            .arg("--port")
            .arg(free_port().to_string())
            .env("HULAHOOP_DATA", data)
            .env_remove("HULAHOOP_EXIT_WITH_PARENT")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("start hulahoop serve");
        let served = Served { child };
        let connection = contract::connection_file(data);
        let deadline = Instant::now() + Duration::from_secs(30);
        while !connection.exists() {
            assert!(
                Instant::now() < deadline,
                "hulahoop serve wrote no connection file within 30 s"
            );
            thread::sleep(Duration::from_millis(100));
        }
        served
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Writes an agent, a task and a running run of it, foreign keys off on this
/// connection so nothing else (a project, a repository) has to exist.
async fn running_run(data: &Path) {
    let options = SqliteConnectOptions::new()
        .filename(contract::database_file(data))
        .foreign_keys(false)
        .busy_timeout(Duration::from_secs(10));
    let mut db = SqliteConnection::connect_with(&options)
        .await
        .expect("open the server's database");
    let workspace: Uuid = sqlx::query_scalar("select id from workspaces limit 1")
        .fetch_optional(&mut db)
        .await
        .unwrap()
        .unwrap_or_else(Uuid::now_v7);
    let (agent, issue, run) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?, 'Developer','pi','opencode-go/model-x',?,?)")
        .bind(agent).bind(workspace).bind(now).bind(now)
        .execute(&mut db).await.expect("insert the agent");
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,null,null,?,1,?,'in_progress',?,?)")
        .bind(issue).bind(workspace).bind(KEY).bind(TITLE).bind(now).bind(now)
        .execute(&mut db).await.expect("insert the task");
    let artifacts = data.join("artifacts").join(run.to_string());
    fs::create_dir_all(&artifacts).unwrap();
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at, started_at, claimed_at, last_heartbeat_at) values (?,?,null,?,1,'','prompt',?,'running','opencode-go/model-x',?,?,?,?)")
        .bind(run).bind(issue).bind(agent)
        .bind(artifacts.to_string_lossy().to_string())
        .bind(now).bind(now).bind(now).bind(now)
        .execute(&mut db).await.expect("insert the running run");
}

fn sha256_line(dir: &Path, name: &str) -> String {
    let output = Command::new("sha256sum")
        .arg(name)
        .current_dir(dir)
        .output()
        .expect("run sha256sum");
    assert!(output.status.success(), "sha256sum {name}");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// A `file://` release of `version` with no asset, signed with `signer`.
fn release(dist: &Path, signer: &Signer, version: &str) {
    fs::create_dir_all(dist).unwrap();
    fs::write(dist.join("VERSION"), format!("{version}\n")).unwrap();
    fs::write(dist.join("SHA256SUMS"), sha256_line(dist, "VERSION")).unwrap();
    signer.sign_file(&dist.join("SHA256SUMS"));
}

/// A `sudo` that logs any call and fails, first on `PATH`.
fn logging_sudo(bin: &Path, log: &Path) -> String {
    fs::create_dir_all(bin).unwrap();
    let sudo = bin.join("sudo");
    fs::write(
        &sudo,
        format!("#!/bin/sh\necho \"$*\" >> '{}'\nexit 1\n", log.display()),
    )
    .unwrap();
    fs::set_permissions(&sudo, fs::Permissions::from_mode(0o755)).unwrap();
    format!("{}:{}", bin.display(), env::var("PATH").unwrap_or_default())
}

fn update(root: &Path, data: &Path, signer: &Signer) -> Output {
    let tmp = root.join("tmp");
    fs::create_dir_all(&tmp).unwrap();
    Command::new(env!("CARGO_BIN_EXE_hulahoop"))
        .arg("update")
        .env(
            "PATH",
            logging_sudo(&root.join("bin"), &root.join("sudo.log")),
        )
        .env("TMPDIR", &tmp)
        .env("HOME", root.join("home"))
        .env("HULAHOOP_DATA", data)
        .env(
            "HULAHOOP_RELEASE_URL",
            format!("file://{}", root.join("dist").display()),
        )
        .env("HULAHOOP_DEV_VERSION", "0.4.0")
        .env("HULAHOOP_DEV_UPDATE_KEY", signer.public_key())
        .env_remove("HULAHOOP_VERSION")
        .output()
        .expect("run hulahoop update")
}

/// What the live server on `data` says at `GET /internal/update`, so the test
/// knows the run is seen before it blames the command.
async fn server_status(data: &Path) -> Value {
    let connection: Value =
        serde_json::from_slice(&fs::read(contract::connection_file(data)).unwrap()).unwrap();
    let url = connection["url"].as_str().expect("the connection's url");
    let token = connection["token"]
        .as_str()
        .expect("the connection's token");
    reqwest::Client::new()
        .get(format!("{}/internal/update", url.trim_end_matches('/')))
        .bearer_auth(token)
        .send()
        .await
        .expect("ask the server what is active")
        .json()
        .await
        .expect("the server's answer")
}

fn text(output: &Output) -> String {
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// A run in flight on the live server keeps `hulahoop update` out: the task
/// is named, the command fails, and no backup was made.
#[tokio::test(flavor = "multi_thread")]
async fn a_running_run_on_the_live_server_names_its_task_and_installs_nothing() {
    let root = temp_dir("running");
    let data = root.join("data");
    fs::create_dir_all(&data).unwrap();
    let signer = Signer::new();
    release(&root.join("dist"), &signer, "0.5.0");
    let served = Served::start(&data);
    running_run(&data).await;
    let status = server_status(&data).await;
    assert_eq!(
        status["active"][0]["task"], KEY,
        "the server sees the run: {status}"
    );

    let output = update(&root, &data, &signer);
    let out = text(&output);
    drop(served);

    assert!(out.contains(KEY), "the task's key: {out}");
    assert!(out.contains(TITLE), "the task's title: {out}");
    assert!(
        out.contains(&format!("{KEY} \"{TITLE}\" is running (Developer).")),
        "{out}"
    );
    assert!(
        out.contains("Nothing was installed. Run hulahoop update --wait to update when it ends."),
        "{out}"
    );
    assert_eq!(output.status.code(), Some(1), "{out}");
    assert!(
        !data.join("install/previous").exists(),
        "no backup was made: {out}"
    );
    assert!(!root.join("sudo.log").exists(), "no sudo ran: {out}");
    let _ = fs::remove_dir_all(&root);
}

//! `hulahoop doctor` asks for an agent CLI (`pi`, `claude`) only when an
//! agent or a workspace's Lumi uses that harness. An absent CLI nobody uses
//! is a `skip` line and does not fail doctor; `jj` is always asked for.
//!
//! The binary is run for real with a PATH that holds only stand-ins, so a
//! program doctor probes and was not given shows as missing.

use hulahoop_server::db::Db;
use hulahoop_server::services::agents::NewAgent;
use hulahoop_server::services::{AgentService, WorkspaceService};
use std::fs::Permissions;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::{env, fs, process};

fn temp_dir(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = env::temp_dir().join(format!(
        "hulahoop-doctor-harness-{tag}-{}-{}",
        process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Stand-ins for `names` in `bin`, each answering with a version.
fn stand_ins(bin: &Path, names: &[&str]) {
    use std::os::unix::fs::PermissionsExt;
    fs::create_dir_all(bin).unwrap();
    for name in names {
        let path = bin.join(name);
        fs::write(&path, format!("#!/bin/sh\necho '{name} 1.0'\n")).unwrap();
        fs::set_permissions(&path, Permissions::from_mode(0o755)).unwrap();
    }
}

/// Doctor on `data`, with nothing on PATH but `bin`.
fn doctor(data: &Path, bin: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_hulahoop"))
        .arg("doctor")
        .env("HULAHOOP_DATA", data)
        .env("PATH", bin)
        .output()
        .expect("run hulahoop doctor")
}

fn text(output: &Output) -> String {
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// The prerequisite line doctor printed for `program`, if any: an `ok`,
/// `fail` or `skip` status, then the name in its column.
fn line_for<'a>(out: &'a str, program: &str) -> Option<&'a str> {
    out.lines().find(|line| {
        (line.starts_with("ok    ") || line.starts_with("fail  ") || line.starts_with("skip  "))
            && line
                .get(6..)
                .and_then(|rest| rest.split_whitespace().next())
                == Some(program)
    })
}

/// Asserts doctor printed a line for `program` starting with `status`.
fn assert_status(out: &str, program: &str, status: &str) {
    let line = line_for(out, program);
    assert!(
        line.is_some_and(|line| line.starts_with(status)),
        "expected `{status}` for {program}, got {line:?}:\n{out}"
    );
}

/// The `skip` line for an absent harness says why it is not needed.
fn assert_skipped(out: &str, program: &str) {
    assert_status(out, program, "skip  ");
    let line = line_for(out, program).unwrap();
    assert!(
        line.contains("not installed; no agent uses it"),
        "the skip line for {program} says why: {line}\n{out}"
    );
}

/// A data directory whose database holds the local workspace, one agent per
/// adapter in `adapters`, and Lumi answering with `lumi` when it is given.
async fn with_agents(data: &Path, adapters: &[&str], lumi: Option<&str>) {
    let db = Db::open(data).await.expect("open db");
    let workspace_id = db.seed_local().await.expect("seed");
    for (n, adapter) in adapters.iter().enumerate() {
        AgentService::new(&db)
            .create(NewAgent {
                workspace_id,
                name: &format!("agent{n}"),
                adapter,
                model: "some-model",
                connector: None,
            })
            .await
            .expect("create agent");
    }
    if let Some(harness) = lumi {
        WorkspaceService::new(&db)
            .set_lumi(workspace_id, harness, "some-model")
            .await
            .expect("set Lumi's harness");
    }
    db.pool.close().await;
}

/// No database at all and only `jj` on the machine: nothing uses either
/// harness, so doctor passes and says it skipped both.
#[test]
fn without_a_database_only_jj_is_needed() {
    let root = temp_dir("none");
    let data = root.join("data");
    fs::create_dir_all(&data).unwrap();
    let bin = root.join("bin");
    stand_ins(&bin, &["jj", "git", "bwrap"]);

    let output = doctor(&data, &bin);
    let out = text(&output);
    assert_status(&out, "jj", "ok    ");
    assert_skipped(&out, "pi");
    assert_skipped(&out, "claude");
    assert!(output.status.success(), "doctor failed:\n{out}");
    let _ = fs::remove_dir_all(root);
}

/// An agent runs on Claude Code and `claude` is absent: doctor fails for
/// it, and still only skips the unused `pi`.
#[tokio::test]
async fn an_agent_on_claude_code_makes_a_missing_claude_fail() {
    let root = temp_dir("claude");
    let data = root.join("data");
    with_agents(&data, &["claude_code"], None).await;
    let bin = root.join("bin");
    stand_ins(&bin, &["jj", "git", "bwrap"]);

    let output = doctor(&data, &bin);
    let out = text(&output);
    assert_status(&out, "claude", "fail  ");
    assert_skipped(&out, "pi");
    assert!(
        !output.status.success(),
        "a missing claude that an agent uses fails doctor:\n{out}"
    );
    let _ = fs::remove_dir_all(root);
}

/// Only fake agents: neither CLI is used, so a machine with only `jj`
/// passes.
#[tokio::test]
async fn only_fake_agents_need_no_agent_cli() {
    let root = temp_dir("fake");
    let data = root.join("data");
    with_agents(&data, &["fake", "fake"], None).await;
    let bin = root.join("bin");
    stand_ins(&bin, &["jj", "git", "bwrap"]);

    let output = doctor(&data, &bin);
    let out = text(&output);
    assert_skipped(&out, "pi");
    assert_skipped(&out, "claude");
    assert!(output.status.success(), "doctor failed:\n{out}");
    let _ = fs::remove_dir_all(root);
}

/// A workspace whose Lumi answers with `pi` needs `pi`, even when no agent
/// uses it.
#[tokio::test]
async fn lumi_on_pi_makes_a_missing_pi_fail() {
    let root = temp_dir("lumi");
    let data = root.join("data");
    with_agents(&data, &["fake"], Some("pi")).await;
    let bin = root.join("bin");
    stand_ins(&bin, &["jj", "git", "bwrap"]);

    let output = doctor(&data, &bin);
    let out = text(&output);
    assert_status(&out, "pi", "fail  ");
    assert_skipped(&out, "claude");
    assert!(
        !output.status.success(),
        "a missing pi that Lumi uses fails doctor:\n{out}"
    );
    let _ = fs::remove_dir_all(root);
}

/// `pi` is installed though nothing uses it: it is still probed and
/// reported `ok`, as before.
#[tokio::test]
async fn an_installed_unused_pi_is_still_reported_ok() {
    let root = temp_dir("present");
    let data = root.join("data");
    with_agents(&data, &["fake"], None).await;
    let bin = root.join("bin");
    stand_ins(&bin, &["jj", "git", "bwrap", "pi"]);

    let output = doctor(&data, &bin);
    let out = text(&output);
    assert_status(&out, "pi", "ok    ");
    assert_skipped(&out, "claude");
    assert!(output.status.success(), "doctor failed:\n{out}");
    let _ = fs::remove_dir_all(root);
}

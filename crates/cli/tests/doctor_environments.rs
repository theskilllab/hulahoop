//! Done when 7: `hulahoop doctor` asks for nix and direnv only when a
//! repository uses the flake environment, and never asks for `just`.
//!
//! The binary is run for real with a PATH that holds only stand-ins, so a
//! program doctor probes and was not given shows as missing. Each stand-in
//! logs that it was called.

use hulahoop_server::db::Db;
use hulahoop_server::services::projects::NewProject;
use hulahoop_server::services::repos::NewRepo;
use hulahoop_server::services::{ProjectService, RepoService};
use hulahoop_server::tenancy::PROJECT_COLORS;
use std::fs::Permissions;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::{env, fs, process};
use uuid::Uuid;

fn temp_dir(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = env::temp_dir().join(format!(
        "hulahoop-doctor-env-{tag}-{}-{}",
        process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Stand-ins for `names` in `bin`, each logging its name to `log` and
/// answering with a version. `git` and `bwrap` are always given: doctor asks
/// for them on Linux whatever the repositories use.
fn stand_ins(bin: &Path, log: &Path, names: &[&str]) {
    use std::os::unix::fs::PermissionsExt;
    fs::create_dir_all(bin).unwrap();
    for name in names.iter().chain(&["git", "bwrap"]) {
        let path = bin.join(name);
        fs::write(
            &path,
            format!(
                "#!/bin/sh\necho '{name}' >> '{}'\necho '{name} 1.0'\n",
                log.display()
            ),
        )
        .unwrap();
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

/// The prerequisite line doctor printed for `program`, if any: an `ok` or
/// `fail` status, then the name in its column.
fn line_for<'a>(out: &'a str, program: &str) -> Option<&'a str> {
    out.lines().find(|line| {
        (line.starts_with("ok    ") || line.starts_with("fail  "))
            && line
                .get(6..)
                .and_then(|rest| rest.split_whitespace().next())
                == Some(program)
    })
}

/// A data directory whose database holds one repository recording
/// `environment`.
async fn with_repository(data: &Path, environment: &str) {
    let db = Db::open(data).await.expect("open db");
    let workspace_id = db.seed_local().await.expect("seed");
    let project_id = Uuid::now_v7();
    let mut tx = db.pool.begin().await.unwrap();
    ProjectService::create_in(
        &mut tx,
        NewProject {
            id: project_id,
            workspace_id,
            name: "Bali",
            prefix: "BAL",
            color: PROJECT_COLORS[0],
        },
    )
    .await
    .unwrap();
    let repo = RepoService::create_in(
        &mut tx,
        NewRepo {
            project_id,
            name: "app",
            remote_url: "https://github.com/example/thing",
            vcs: "jj",
            base_bookmark: "main",
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    sqlx::query("update repos set environment = ? where id = ?")
        .bind(environment)
        .bind(repo)
        .execute(&db.pool)
        .await
        .expect("the repos table records an environment");
    db.pool.close().await;
}

const ALWAYS: [&str; 3] = ["jj", "pi", "claude"];

/// A repository on the host environment: nix and direnv are not on the
/// PATH, and doctor neither mentions them nor fails for them.
#[tokio::test]
async fn a_host_only_install_is_not_asked_for_nix_or_direnv() {
    let root = temp_dir("host");
    let data = root.join("data");
    with_repository(&data, "host").await;
    let (bin, log) = (root.join("bin"), root.join("calls.log"));
    stand_ins(&bin, &log, &ALWAYS);

    let output = doctor(&data, &bin);
    let out = text(&output);
    for program in ["nix", "direnv", "just"] {
        assert_eq!(
            line_for(&out, program),
            None,
            "{program} was asked for:\n{out}"
        );
    }
    for program in ALWAYS {
        assert!(
            line_for(&out, program).is_some(),
            "{program} was not asked for:\n{out}"
        );
    }
    assert!(output.status.success(), "doctor failed:\n{out}");
    let _ = fs::remove_dir_all(root);
}

/// A repository on the flake environment: doctor probes nix and direnv,
/// and fails when one of them is missing.
#[tokio::test]
async fn a_flake_repository_makes_doctor_ask_for_nix_and_direnv() {
    let root = temp_dir("flake");
    let data = root.join("data");
    with_repository(&data, "flake").await;
    let (bin, log) = (root.join("bin"), root.join("calls.log"));
    let mut given = ALWAYS.to_vec();
    given.push("nix");
    stand_ins(&bin, &log, &given);

    let output = doctor(&data, &bin);
    let out = text(&output);
    let calls = fs::read_to_string(&log).unwrap_or_default();
    assert!(
        calls.lines().any(|call| call == "nix"),
        "nix was not probed:\n{out}"
    );
    assert!(
        line_for(&out, "nix").is_some_and(|line| line.starts_with("ok")),
        "nix is there:\n{out}"
    );
    assert!(
        line_for(&out, "direnv").is_some_and(|line| line.starts_with("fail")),
        "direnv is missing and said so:\n{out}"
    );
    assert_eq!(line_for(&out, "just"), None, "just was asked for:\n{out}");
    assert!(
        !output.status.success(),
        "a missing direnv fails doctor:\n{out}"
    );
    let _ = fs::remove_dir_all(root);
}

/// No database at all: no repository uses the flake, so neither nix nor
/// direnv is probed, even when they are there.
#[tokio::test]
async fn without_a_database_neither_nix_nor_direnv_is_probed() {
    let root = temp_dir("none");
    let data = root.join("data");
    fs::create_dir_all(&data).unwrap();
    let (bin, log) = (root.join("bin"), root.join("calls.log"));
    let mut given = ALWAYS.to_vec();
    given.extend(["nix", "direnv", "just"]);
    stand_ins(&bin, &log, &given);

    let output = doctor(&data, &bin);
    let out = text(&output);
    let calls = fs::read_to_string(&log).unwrap_or_default();
    for program in ["nix", "direnv", "just"] {
        assert!(
            !calls.lines().any(|call| call == program),
            "{program} was probed:\n{calls}\n{out}"
        );
        assert_eq!(
            line_for(&out, program),
            None,
            "{program} was asked for:\n{out}"
        );
    }
    assert!(output.status.success(), "doctor failed:\n{out}");
    let _ = fs::remove_dir_all(root);
}

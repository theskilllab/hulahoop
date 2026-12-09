//! Done when 7: on Linux, `hulahoop doctor` reports `git` and whether a
//! sandbox can start, with the same reasons the install gives.
//!
//! The binary is run for real with a PATH that holds only stand-ins, so a
//! program it was not given shows as missing.

use std::fs::Permissions;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::{env, fs, process};

const BWRAP_WHY: &str = "Every agent run happens inside a sandbox, so an agent can touch only the files of its own task. bubblewrap (the bwrap program) is what builds that sandbox.";
const GIT_WHY: &str = "Hulahoop fetches your repositories and pushes each task's branch with git.";

fn temp_dir(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = env::temp_dir().join(format!(
        "hulahoop-doctor-sandbox-{tag}-{}-{}",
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

/// Doctor with no database and nothing on PATH but `bin`.
fn doctor(root: &Path, bin: &Path, sandbox: Option<&str>) -> Output {
    let data = root.join("data");
    fs::create_dir_all(&data).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_hulahoop"));
    command
        .arg("doctor")
        .env("HULAHOOP_DATA", &data)
        .env("PATH", bin)
        .env_remove("HULAHOOP_BWRAP")
        .env_remove("HULAHOOP_AGENT_SANDBOX");
    if let Some(value) = sandbox {
        command.env("HULAHOOP_AGENT_SANDBOX", value);
    }
    command.output().expect("run hulahoop doctor")
}

fn text(output: &Output) -> String {
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// The text of the line that starts with `status` and names `subject`, with
/// any lines that continue it.
fn line<'a>(out: &'a str, status: &str, subject: &str) -> Option<&'a str> {
    let prefix = format!("{status:<6}{subject} ");
    let start = out.find(&prefix)?;
    Some(&out[start..])
}

fn collapsed(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn a_missing_bubblewrap_fails_doctor_with_the_reason() {
    if !cfg!(target_os = "linux") {
        return;
    }
    let root = temp_dir("no-bwrap");
    let bin = root.join("bin");
    stand_ins(&bin, &["jj", "git"]);

    let output = doctor(&root, &bin, None);
    let out = text(&output);
    let sandbox =
        line(&out, "fail", "sandbox").unwrap_or_else(|| panic!("a fail sandbox line:\n{out}"));
    assert!(collapsed(sandbox).contains(BWRAP_WHY), "{out}");
    assert!(out.contains("hulahoop install"), "{out}");
    assert!(
        !output.status.success(),
        "a missing bubblewrap fails doctor:\n{out}"
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_sandbox_switched_off_is_skipped() {
    if !cfg!(target_os = "linux") {
        return;
    }
    let root = temp_dir("off");
    let bin = root.join("bin");
    stand_ins(&bin, &["jj", "git"]);

    let output = doctor(&root, &bin, Some("off"));
    let out = text(&output);
    assert!(
        line(&out, "skip", "sandbox").is_some(),
        "a skip sandbox line:\n{out}"
    );
    assert!(line(&out, "fail", "sandbox").is_none(), "{out}");
    assert!(output.status.success(), "a skip is not a failure:\n{out}");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_missing_git_fails_doctor_with_the_reason() {
    if !cfg!(target_os = "linux") {
        return;
    }
    let root = temp_dir("no-git");
    let bin = root.join("bin");
    stand_ins(&bin, &["jj", "bwrap"]);

    let output = doctor(&root, &bin, None);
    let out = text(&output);
    let git = line(&out, "fail", "git").unwrap_or_else(|| panic!("a fail git line:\n{out}"));
    assert!(collapsed(git).contains(GIT_WHY), "{out}");
    assert!(
        line(&out, "ok", "sandbox").is_some(),
        "the bwrap stand-in starts:\n{out}"
    );
    assert!(
        !output.status.success(),
        "a missing git fails doctor:\n{out}"
    );
    let _ = fs::remove_dir_all(root);
}

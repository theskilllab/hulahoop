//! Acceptance tests for the tools a Linux release carries: a `tools`
//! directory beside the real executable goes first on the binary's own PATH,
//! so `doctor`, `up` and the service find the bundled `jj` with no change to
//! a person's shell. Without that directory (the nix build, the Mac app)
//! nothing changes.
//!
//! The built binary is copied into a pack laid out as the tarball is, and
//! `doctor` is run on a PATH that has no `jj` of its own.

use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::{env, fs, process};

fn temp_dir(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "hulahoop-bundled-{tag}-{}-{}",
        process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn executable(path: &Path, text: &str) {
    fs::write(path, text).unwrap();
    fs::set_permissions(path, Permissions::from_mode(0o755)).unwrap();
}

/// A copy of the built binary at `<pack>/hulahoop`, as the tarball unpacks.
fn pack(root: &Path, with_tools: bool) -> PathBuf {
    let pack = root.join("pack");
    fs::create_dir_all(&pack).unwrap();
    let exe = pack.join("hulahoop");
    if fs::hard_link(env!("CARGO_BIN_EXE_hulahoop"), &exe).is_err() {
        fs::copy(env!("CARGO_BIN_EXE_hulahoop"), &exe).unwrap();
    }
    if with_tools {
        fs::create_dir_all(pack.join("tools")).unwrap();
        executable(
            &pack.join("tools/jj"),
            "#!/bin/sh\necho 'jj 0.47.1-bundled'\n",
        );
    }
    pack
}

/// A PATH holding `git` and nothing named `jj`: every directory of the real
/// PATH that has a `jj` is dropped, as `environments.sh` does on this machine.
fn path_without_jj(root: &Path) -> String {
    let own = root.join("bin");
    fs::create_dir_all(&own).unwrap();
    executable(&own.join("git"), "#!/bin/sh\necho 'git version 2.0'\n");
    let mut dirs = vec![own.display().to_string()];
    for dir in env::split_paths(&env::var_os("PATH").unwrap_or_default()) {
        if !dir.join("jj").exists() {
            dirs.push(dir.display().to_string());
        }
    }
    dirs.join(":")
}

fn doctor(exe: &Path, root: &Path, path: &str) -> Output {
    let data = root.join("data");
    fs::create_dir_all(&data).unwrap();
    Command::new(exe)
        .arg("doctor")
        .env("HULAHOOP_DATA", data)
        .env("PATH", path)
        .output()
        .expect("run hulahoop doctor")
}

fn jj_line(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find(|l| l.get(6..9) == Some("jj "))
        .unwrap_or("")
        .to_string()
}

#[test]
fn a_tools_directory_beside_the_binary_gives_doctor_its_jj() {
    let root = temp_dir("with");
    let exe = pack(&root, true).join("hulahoop");
    let path = path_without_jj(&root);

    let output = doctor(&exe, &root, &path);
    let line = jj_line(&output);
    assert!(
        line.starts_with("ok    jj ") && line.contains("0.47.1-bundled"),
        "doctor found the bundled jj: {line:?}\n{}",
        String::from_utf8_lossy(&output.stdout)
    );
    let _ = fs::remove_dir_all(root);
}

/// The same binary with no `tools` beside it leaves PATH alone: there is no
/// `jj` to find, and doctor says so.
#[test]
fn without_a_tools_directory_path_is_left_alone() {
    let root = temp_dir("without");
    let exe = pack(&root, false).join("hulahoop");
    let path = path_without_jj(&root);

    let output = doctor(&exe, &root, &path);
    let line = jj_line(&output);
    assert!(
        line.starts_with("fail  jj "),
        "no jj anywhere, so doctor fails it: {line:?}\n{}",
        String::from_utf8_lossy(&output.stdout)
    );
    let _ = fs::remove_dir_all(root);
}

/// The bundled tools come before a `jj` the person already has on PATH, so
/// the service runs the version the release was tested with.
#[test]
fn the_bundled_jj_comes_before_one_already_on_path() {
    let root = temp_dir("first");
    let exe = pack(&root, true).join("hulahoop");
    let theirs = root.join("theirs");
    fs::create_dir_all(&theirs).unwrap();
    executable(&theirs.join("jj"), "#!/bin/sh\necho 'jj 0.1.0-theirs'\n");
    let path = format!("{}:{}", theirs.display(), path_without_jj(&root));

    let output = doctor(&exe, &root, &path);
    let line = jj_line(&output);
    assert!(
        line.contains("0.47.1-bundled"),
        "the bundled jj wins: {line:?}"
    );
    let _ = fs::remove_dir_all(root);
}

//! Acceptance tests for `hulahoop install` that hold on any machine: it is
//! listed in the help, and where it must refuse it refuses before it changes
//! anything. The install itself needs root and systemd, so it is proven by
//! `tests/e2e/installed.sh` in CI's `without-nix` job.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::{env, fs, process};

fn temp_dir(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = env::temp_dir().join(format!(
        "hulahoop-install-command-{tag}-{}-{}",
        process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn text(output: &Output) -> String {
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn is_nixos() -> bool {
    Path::new("/etc/NIXOS").exists()
        || fs::read_to_string("/etc/os-release")
            .map(|t| t.lines().any(|l| l.trim() == "ID=nixos"))
            .unwrap_or(false)
}

fn is_root() -> bool {
    let out = Command::new("id").arg("-u").output().expect("run id -u");
    String::from_utf8_lossy(&out.stdout).trim() == "0"
}

/// The first refusal this machine meets, in the order the plan checks them,
/// and a word the message must carry. `None` when the machine would install.
fn expected_refusal(home_set: bool) -> Option<&'static str> {
    if !cfg!(target_os = "linux") {
        Some("Linux")
    } else if is_nixos() {
        Some("services.hulahoop")
    } else if !Path::new("/run/systemd/system").exists() {
        Some("systemd")
    } else if is_root() {
        Some("sudo")
    } else if !home_set {
        Some("whose service")
    } else {
        None
    }
}

/// A `sudo` stand-in in front of PATH: any call is logged, so a refusal can be
/// shown to have run no elevated command.
fn sudo_trap(root: &Path) -> (PathBuf, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let bin = root.join("bin");
    let log = root.join("sudo.log");
    fs::create_dir_all(&bin).unwrap();
    let sudo = bin.join("sudo");
    fs::write(
        &sudo,
        format!("#!/bin/sh\necho \"$*\" >> '{}'\nexit 1\n", log.display()),
    )
    .unwrap();
    fs::set_permissions(&sudo, fs::Permissions::from_mode(0o755)).unwrap();
    (bin, log)
}

fn install(root: &Path, home: Option<&Path>, args: &[&str]) -> Output {
    let (bin, _) = sudo_trap(root);
    let path = format!("{}:{}", bin.display(), env::var("PATH").unwrap_or_default());
    let mut command = Command::new(env!("CARGO_BIN_EXE_hulahoop"));
    command
        .arg("install")
        .args(args)
        .env("PATH", path)
        .env_remove("HULAHOOP_DATA")
        .env_remove("XDG_DATA_HOME");
    match home {
        Some(home) => command.env("HOME", home),
        None => command.env_remove("HOME"),
    };
    command.output().expect("run hulahoop install")
}

#[test]
fn help_lists_the_install_command() {
    let output = Command::new(env!("CARGO_BIN_EXE_hulahoop"))
        .arg("help")
        .output()
        .expect("run hulahoop help");
    let out = text(&output);
    assert!(
        out.lines()
            .any(|l| l.trim_start().starts_with("hulahoop install")),
        "help has a `hulahoop install` line:\n{out}"
    );
    assert!(
        out.contains("--refresh-path"),
        "help mentions --refresh-path:\n{out}"
    );
}

/// The flags that answer the prerequisite questions ahead, or decline them.
#[test]
fn help_lists_the_prerequisite_flags() {
    let output = Command::new(env!("CARGO_BIN_EXE_hulahoop"))
        .arg("help")
        .output()
        .expect("run hulahoop help");
    let out = text(&output);
    for flag in [
        "--install-packages",
        "--sandbox narrow|wide",
        "--prerequisites-by-hand",
    ] {
        assert!(out.contains(flag), "help mentions {flag}:\n{out}");
    }
}

/// `install` is a known command: it never falls through to "unknown command".
#[test]
fn install_is_a_command_the_binary_knows() {
    let root = temp_dir("known");
    let output = install(&root, Some(&root.join("home")), &[]);
    let out = text(&output);
    assert!(!out.contains("unknown command"), "{out}");
    let _ = fs::remove_dir_all(root);
}

/// Where this machine must be refused (NixOS, no systemd, root), the refusal
/// is one error naming why, and nothing is created or run: no data
/// directory, no unit, no `sudo`. On the agent machine this is the NixOS
/// refusal, which names the module.
#[test]
fn a_refused_machine_gets_one_reason_and_no_change() {
    let Some(reason) = expected_refusal(true) else {
        eprintln!("skipped: this machine would install for real");
        return;
    };
    let root = temp_dir("refused");
    let home = root.join("home");
    fs::create_dir_all(&home).unwrap();

    let output = install(&root, Some(&home), &[]);
    let out = text(&output);
    assert!(!output.status.success(), "install must refuse here:\n{out}");
    assert!(out.contains(reason), "the refusal names {reason:?}:\n{out}");
    assert_eq!(
        fs::read_dir(&home).unwrap().count(),
        0,
        "nothing written under HOME:\n{out}"
    );
    assert!(
        !root.join("sudo.log").exists(),
        "no sudo was run:\n{}",
        fs::read_to_string(root.join("sudo.log")).unwrap_or_default()
    );
    assert!(
        !out.lines().any(|l| l.starts_with("sudo ")),
        "no elevated command was even printed:\n{out}"
    );
    let _ = fs::remove_dir_all(root);
}

/// On NixOS the refusal points to the module and to the install guide's
/// Nix section, so a person knows what to use instead.
#[test]
fn on_nixos_install_points_to_the_module() {
    if !cfg!(target_os = "linux") || !is_nixos() {
        eprintln!("skipped: not NixOS");
        return;
    }
    let root = temp_dir("nixos");
    let output = install(&root, Some(&root.join("home")), &[]);
    let out = text(&output);
    assert!(!output.status.success(), "{out}");
    assert!(out.contains("services.hulahoop"), "{out}");
    assert!(out.contains("docs/INSTALL.md"), "{out}");
    let _ = fs::remove_dir_all(root);
}

/// With no HOME it cannot tell whose service it is setting up; that, or an
/// earlier refusal, stops it before any change.
#[test]
fn without_home_install_refuses() {
    let root = temp_dir("nohome");
    let reason = expected_refusal(false).expect("no HOME is always a refusal");
    let output = install(&root, None, &[]);
    let out = text(&output);
    assert!(!output.status.success(), "{out}");
    assert!(out.contains(reason), "the refusal names {reason:?}:\n{out}");
    assert!(!root.join("sudo.log").exists(), "no sudo was run");
    let _ = fs::remove_dir_all(root);
}

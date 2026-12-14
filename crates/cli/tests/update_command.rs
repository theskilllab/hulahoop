//! Acceptance tests for `hulahoop update` and `hulahoop update --check`, the
//! built binary against a `file://` release made here and signed with a key
//! made here. The binary of a test build is the unpacked kind; the release
//! number and the update key come from `HULAHOOP_DEV_VERSION` and
//! `HULAHOOP_DEV_UPDATE_KEY`. No real GitHub release is read.
//!
//! The release holds `SHA256SUMS`, `VERSION` and `SHA256SUMS.sig` and no asset
//! at all, so a command that downloaded one would fail.

#[path = "support/signing.rs"]
mod signing;

use signing::Signer;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::{env, fs, process};

fn temp_dir(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = env::temp_dir().join(format!(
        "hulahoop-update-command-{tag}-{}-{}",
        process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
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

/// One test's world: a release directory, a private `TMPDIR`, a `sudo` that
/// logs any call, and the key the release is signed with.
struct World {
    root: PathBuf,
    dist: PathBuf,
    tmp: PathBuf,
    bin: PathBuf,
    signer: Signer,
}

impl World {
    fn new(tag: &str) -> World {
        let root = temp_dir(tag);
        let world = World {
            dist: root.join("dist"),
            tmp: root.join("tmp"),
            bin: root.join("bin"),
            root,
            signer: Signer::new(),
        };
        for dir in [&world.dist, &world.tmp, &world.bin] {
            fs::create_dir_all(dir).unwrap();
        }
        let sudo = world.bin.join("sudo");
        fs::write(
            &sudo,
            format!(
                "#!/bin/sh\necho \"$*\" >> '{}'\nexit 1\n",
                world.root.join("sudo.log").display()
            ),
        )
        .unwrap();
        fs::set_permissions(&sudo, fs::Permissions::from_mode(0o755)).unwrap();
        world
    }

    /// A release whose `VERSION` is `version`, listed in `SHA256SUMS`, and
    /// `SHA256SUMS` signed with this world's key.
    fn release(&self, version: &str) {
        fs::write(self.dist.join("VERSION"), format!("{version}\n")).unwrap();
        fs::write(
            self.dist.join("SHA256SUMS"),
            sha256_line(&self.dist, "VERSION"),
        )
        .unwrap();
        self.signer.sign_file(&self.dist.join("SHA256SUMS"));
    }

    /// The binary with `installed` as its release number (none: a development
    /// build) and `key` as its update key (none: a build without one).
    fn run(&self, installed: Option<&str>, key: Option<&str>, args: &[&str]) -> Output {
        let path = format!(
            "{}:{}",
            self.bin.display(),
            env::var("PATH").unwrap_or_default()
        );
        let mut command = Command::new(env!("CARGO_BIN_EXE_hulahoop"));
        command
            .arg("update")
            .args(args)
            .env("PATH", path)
            .env("TMPDIR", &self.tmp)
            .env("HOME", self.root.join("home"))
            .env("HULAHOOP_DATA", self.root.join("data"))
            .env(
                "HULAHOOP_RELEASE_URL",
                format!("file://{}", self.dist.display()),
            )
            .env("HULAHOOP_VERSION", "v0.0.1")
            .env_remove("HULAHOOP_DEV_VERSION")
            .env_remove("HULAHOOP_DEV_UPDATE_KEY");
        if let Some(installed) = installed {
            command.env("HULAHOOP_DEV_VERSION", installed);
        }
        if let Some(key) = key {
            command.env("HULAHOOP_DEV_UPDATE_KEY", key);
        }
        command.output().expect("run hulahoop update")
    }

    /// The binary with release 0.4.0 and this world's key.
    fn run_signed(&self, args: &[&str]) -> Output {
        let key = self.signer.public_key();
        self.run(Some("0.4.0"), Some(&key), args)
    }

    /// Nothing was installed: no `sudo` ran, no work directory is left in
    /// `TMPDIR`, and the release still holds only what it was given.
    fn assert_nothing_installed(&self, out: &str) {
        assert!(!self.root.join("sudo.log").exists(), "no sudo ran:\n{out}");
        let left: Vec<_> = fs::read_dir(&self.tmp)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert!(left.is_empty(), "TMPDIR is left empty: {left:?}\n{out}");
        let mut names: Vec<String> = fs::read_dir(&self.dist)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert!(
            names.iter().all(|name| !name.ends_with(".tar.gz")),
            "the release holds no asset: {names:?}"
        );
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn text(output: &Output) -> String {
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// `--check` on a release newer than the installed one prints both and says
/// how to install it, having downloaded no asset.
#[test]
fn check_prints_the_installed_and_the_latest_release_and_downloads_no_asset() {
    let world = World::new("check");
    world.release("0.5.0");

    let output = world.run_signed(&["--check"]);
    let out = text(&output);
    assert_eq!(output.status.code(), Some(0), "{out}");
    let printed = stdout(&output);
    assert!(printed.contains("installed: 0.4.0\n"), "{out}");
    assert!(
        printed.contains("latest:    0.5.0\n"),
        "verified, so unmarked:\n{out}"
    );
    assert!(!printed.contains("not verified"), "{out}");
    assert!(
        printed.contains("Hulahoop 0.5.0 is available. Run hulahoop update to install it."),
        "{out}"
    );
    world.assert_nothing_installed(&out);
}

/// A signature made with another key is refused, naming the key.
#[test]
fn a_signature_from_another_key_is_refused() {
    let world = World::new("other-key");
    world.release("0.5.0");
    let other = Signer::new().public_key();

    for args in [&["--check"][..], &[][..]] {
        let output = world.run(Some("0.4.0"), Some(&other), args);
        let out = text(&output);
        assert_eq!(output.status.code(), Some(1), "{args:?}: {out}");
        assert!(
            out.contains("the signature of SHA256SUMS does not match this build's update key"),
            "{args:?}: {out}"
        );
        assert!(
            !stdout(&output).contains("latest:"),
            "no latest is printed: {out}"
        );
        world.assert_nothing_installed(&out);
    }
}

/// A release with no `SHA256SUMS.sig` is not signed, and is refused as such.
#[test]
fn a_release_without_a_signature_is_refused() {
    let world = World::new("unsigned");
    world.release("0.5.0");
    fs::remove_file(world.dist.join("SHA256SUMS.sig")).unwrap();

    let output = world.run_signed(&["--check"]);
    let out = text(&output);
    assert_eq!(output.status.code(), Some(1), "{out}");
    assert!(out.contains("this release is not signed"), "{out}");
    assert!(out.contains("SHA256SUMS.sig"), "{out}");
    assert!(
        !out.contains("hulahoop update: hulahoop update:"),
        "the script's prefix is dropped: {out}"
    );
}

/// A `VERSION` that is not the one `SHA256SUMS` lists is refused, naming it.
#[test]
fn a_version_that_does_not_match_its_checksum_is_refused() {
    let world = World::new("tampered");
    world.release("0.5.0");
    fs::write(world.dist.join("VERSION"), "0.9.0\n").unwrap();

    let output = world.run_signed(&["--check"]);
    let out = text(&output);
    assert_eq!(output.status.code(), Some(1), "{out}");
    assert!(
        out.contains("VERSION does not match its checksum in SHA256SUMS"),
        "{out}"
    );
    assert!(!out.contains("0.9.0 is available"), "{out}");
}

/// The latest release installed: both commands say so and succeed.
#[test]
fn an_equal_release_is_the_latest_for_update_and_for_check() {
    let world = World::new("equal");
    world.release("0.5.0");
    let key = world.signer.public_key();

    for args in [&["--check"][..], &[][..]] {
        let output = world.run(Some("0.5.0"), Some(&key), args);
        let out = text(&output);
        assert_eq!(output.status.code(), Some(0), "{args:?}: {out}");
        assert!(
            stdout(&output).contains("Hulahoop 0.5.0 is the latest release."),
            "{args:?}: {out}"
        );
        world.assert_nothing_installed(&out);
    }
}

/// An installed release above the latest is left alone.
#[test]
fn an_older_release_installs_nothing_and_succeeds() {
    let world = World::new("older");
    world.release("0.5.0");
    let key = world.signer.public_key();

    for args in [&["--check"][..], &[][..]] {
        let output = world.run(Some("0.6.0"), Some(&key), args);
        let out = text(&output);
        assert_eq!(output.status.code(), Some(0), "{args:?}: {out}");
        assert!(
            stdout(&output).contains("Hulahoop 0.6.0 is newer than the latest release."),
            "{args:?}: {out}"
        );
        world.assert_nothing_installed(&out);
    }
}

/// A `VERSION` that is not a release number is refused, quoting both.
#[test]
fn a_release_candidate_version_is_refused() {
    let world = World::new("rc");
    world.release("0.5.0-rc1");

    let output = world.run_signed(&["--check"]);
    let out = text(&output);
    assert_eq!(output.status.code(), Some(1), "{out}");
    assert!(
        out.contains(
            "the release's VERSION is \"0.5.0-rc1\" and the installed one is \"0.4.0\"; both must be release numbers. Nothing was installed."
        ),
        "{out}"
    );
    world.assert_nothing_installed(&out);
}

/// A newer release without `--check` is not installed by this command yet:
/// A newer release on a binary that is not the service's: the update of an
/// unpacked binary comes with a later release, so it is refused, having
/// installed nothing and made no backup.
#[test]
fn a_newer_release_on_an_unpacked_binary_is_refused() {
    let world = World::new("newer");
    world.release("0.5.0");

    let output = world.run_signed(&[]);
    let out = text(&output);
    assert_eq!(output.status.code(), Some(1), "{out}");
    assert!(
        out.contains(
            "updating a binary run from an unpacked release comes with a later release of this command; download the new asset and replace this one by hand"
        ),
        "{out}"
    );
    assert!(
        !out.contains("this build cannot install it yet"),
        "the old refusal is gone: {out}"
    );
    world.assert_nothing_installed(&out);
    assert!(
        !world.root.join("data/install/previous").exists(),
        "no backup was made: {out}"
    );
}

/// A build with no update key cannot verify a release: `update` refuses and
/// names the install script; `--check` prints the latest marked not verified.
#[test]
fn a_build_without_a_key_checks_unverified_and_never_updates() {
    let world = World::new("no-key");
    world.release("0.5.0");

    let output = world.run(Some("0.4.0"), None, &[]);
    let out = text(&output);
    assert_eq!(output.status.code(), Some(1), "{out}");
    assert!(
        out.contains(
            "this build has no update key, so it cannot verify a release; use the install script (docs/UBUNTU.md)"
        ),
        "{out}"
    );
    world.assert_nothing_installed(&out);

    let output = world.run(Some("0.4.0"), None, &["--check"]);
    let out = text(&output);
    assert_eq!(output.status.code(), Some(0), "{out}");
    let printed = stdout(&output);
    assert!(printed.contains("installed: 0.4.0\n"), "{out}");
    assert!(
        printed.contains("latest:    0.5.0 (not verified: this build has no update key)\n"),
        "{out}"
    );
    world.assert_nothing_installed(&out);
}

/// A build with no release number: `update` refuses before reading anything;
/// `--check` prints that it is a development build, and the latest.
#[test]
fn a_development_build_checks_and_never_updates() {
    let world = World::new("development");
    world.release("0.5.0");
    let key = world.signer.public_key();

    let output = world.run(None, Some(&key), &[]);
    let out = text(&output);
    assert_eq!(output.status.code(), Some(1), "{out}");
    assert!(
        out.contains(
            "this is a development build with no release number; hulahoop update --check shows the latest release"
        ),
        "{out}"
    );
    world.assert_nothing_installed(&out);

    let output = world.run(None, Some(&key), &["--check"]);
    let out = text(&output);
    assert_eq!(output.status.code(), Some(0), "{out}");
    let printed = stdout(&output);
    assert!(
        printed.contains("installed: a development build\n"),
        "{out}"
    );
    assert!(printed.contains("latest:    0.5.0\n"), "{out}");
    assert!(
        !printed.contains("is available"),
        "a development build ends there: {out}"
    );
    world.assert_nothing_installed(&out);
}

/// `upgrade` is not another name for it.
#[test]
fn upgrade_is_an_unknown_command() {
    let output = Command::new(env!("CARGO_BIN_EXE_hulahoop"))
        .arg("upgrade")
        .output()
        .expect("run hulahoop upgrade");
    let out = text(&output);
    assert_eq!(output.status.code(), Some(1), "{out}");
    assert!(out.contains("unknown command upgrade"), "{out}");
}

/// An argument it does not know, and `--wait` with `--check`, are refused
/// before anything is read.
#[test]
fn unknown_arguments_and_check_with_wait_are_refused() {
    let world = World::new("arguments");
    world.release("0.5.0");

    let output = world.run_signed(&["--frobnicate"]);
    let out = text(&output);
    assert_eq!(output.status.code(), Some(1), "{out}");
    assert!(out.contains("unknown argument --frobnicate"), "{out}");
    assert!(!stdout(&output).contains("latest:"), "{out}");

    for args in [&["--check", "--wait"][..], &["--wait", "--check"][..]] {
        let output = world.run_signed(args);
        let out = text(&output);
        assert_eq!(output.status.code(), Some(1), "{args:?}: {out}");
        assert!(
            out.contains("--wait goes with hulahoop update, not with --check"),
            "{args:?}: {out}"
        );
        assert!(!stdout(&output).contains("latest:"), "{args:?}: {out}");
    }
}

/// The help lists the command and its two flags.
#[test]
fn the_help_lists_update_and_its_flags() {
    let output = Command::new(env!("CARGO_BIN_EXE_hulahoop"))
        .arg("help")
        .output()
        .expect("run hulahoop help");
    let out = text(&output);
    assert!(out.contains("hulahoop update"), "{out}");
    assert!(out.contains("--check"), "{out}");
    assert!(out.contains("--wait"), "{out}");
}

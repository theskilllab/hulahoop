//! Acceptance tests for `scripts/install.sh`, the download script: it picks the
//! release for the machine, checks it against `SHA256SUMS`, and hands over to
//! the `hulahoop install` inside it.
//!
//! The release is a `file://` directory built here, as CI points the script at
//! the build under test. Its `hulahoop` is a stand-in that logs its argv, and
//! `uname`, `sudo` and (where the address is under test) `curl` are stand-ins
//! too, so nothing here needs root, a network or a particular machine.

use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::{env, fs, process};

const X86: &str = "hulahoop-x86_64-unknown-linux-gnu.tar.gz";
const ARM: &str = "hulahoop-aarch64-unknown-linux-gnu.tar.gz";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn temp_dir(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = env::temp_dir().join(format!(
        "hulahoop-install-script-{tag}-{}-{}",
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

/// One test's world: a release directory, a PATH of stand-ins in front of the
/// real one, a private `TMPDIR`, and a log every stand-in writes to.
struct World {
    root: PathBuf,
    dist: PathBuf,
    bin: PathBuf,
    tmp: PathBuf,
    log: PathBuf,
}

impl World {
    fn new(tag: &str, system: &str, machine: &str) -> World {
        assert!(
            repo_root().join("scripts/install.sh").is_file(),
            "scripts/install.sh exists"
        );
        let root = temp_dir(tag);
        let world = World {
            dist: root.join("dist"),
            bin: root.join("bin"),
            tmp: root.join("tmp"),
            log: root.join("calls.log"),
            root,
        };
        for dir in [&world.dist, &world.bin, &world.tmp] {
            fs::create_dir_all(dir).unwrap();
        }
        let log = world.log.display();
        executable(
            &world.bin.join("uname"),
            &format!(
                "#!/bin/sh\ncase \"$1\" in\n  -m) echo '{machine}' ;;\n  *) echo '{system}' ;;\nesac\n"
            ),
        );
        executable(
            &world.bin.join("sudo"),
            &format!("#!/bin/sh\necho \"sudo argv: $*\" >> '{log}'\nexit 1\n"),
        );
        world
    }

    /// Packs a release asset whose `hulahoop` logs its argv and exits 7, and
    /// lists it in `SHA256SUMS`.
    fn release(&self, asset: &str) {
        let pack = self.root.join(format!("pack-{asset}"));
        fs::create_dir_all(pack.join("tools")).unwrap();
        executable(
            &pack.join("hulahoop"),
            &format!(
                "#!/bin/sh\necho \"hulahoop argv: $*\" >> '{}'\necho 'stand-in install ran'\nexit 7\n",
                self.log.display()
            ),
        );
        executable(&pack.join("tools/jj"), "#!/bin/sh\necho 'jj 0.47.1'\n");
        let status = Command::new("tar")
            .arg("-czf")
            .arg(self.dist.join(asset))
            .arg("-C")
            .arg(&pack)
            .args(["hulahoop", "tools"])
            .status()
            .expect("run tar");
        assert!(status.success(), "tar failed");
        let sums = Command::new("sha256sum")
            .arg(asset)
            .current_dir(&self.dist)
            .output()
            .expect("run sha256sum");
        let mut text = fs::read_to_string(self.dist.join("SHA256SUMS")).unwrap_or_default();
        text.push_str(&String::from_utf8_lossy(&sums.stdout));
        fs::write(self.dist.join("SHA256SUMS"), text).unwrap();
    }

    fn command(&self, args: &[&str]) -> Command {
        let path = format!(
            "{}:{}",
            self.bin.display(),
            env::var("PATH").unwrap_or_default()
        );
        let mut command = Command::new("bash");
        command
            .arg(repo_root().join("scripts/install.sh"))
            .args(args)
            .env("PATH", path)
            .env("TMPDIR", &self.tmp)
            .env("HOME", self.root.join("home"))
            .env_remove("HULAHOOP_RELEASE_URL")
            .env_remove("HULAHOOP_VERSION");
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args)
            .env(
                "HULAHOOP_RELEASE_URL",
                format!("file://{}", self.dist.display()),
            )
            .output()
            .expect("run scripts/install.sh")
    }

    fn calls(&self) -> String {
        fs::read_to_string(&self.log).unwrap_or_default()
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

/// The script is bash with strict mode and its body in `main`, so a download
/// cut off half way runs nothing.
#[test]
fn the_script_is_strict_bash_with_its_body_in_main() {
    let script = fs::read_to_string(repo_root().join("scripts/install.sh"))
        .expect("scripts/install.sh exists");
    assert!(script.starts_with("#!"), "a shebang line");
    assert!(script.contains("set -euo pipefail"));
    let last = script.lines().rev().find(|l| !l.trim().is_empty()).unwrap();
    assert!(
        last.trim().starts_with("main"),
        "the last line calls main: {last}"
    );
}

/// On an x86_64 Linux machine it unpacks the matching asset, runs its
/// `hulahoop install` with the script's own arguments, and exits with its
/// status, leaving no temporary directory behind.
#[test]
fn it_runs_the_install_step_of_the_checked_release_and_passes_its_status() {
    let world = World::new("happy", "Linux", "x86_64");
    world.release(X86);

    let output = world.run(&["--port", "9100", "--refresh-path"]);
    let out = text(&output);
    assert_eq!(
        output.status.code(),
        Some(7),
        "the install's status:\n{out}"
    );
    assert!(
        world
            .calls()
            .contains("hulahoop argv: install --port 9100 --refresh-path"),
        "the install step got the script's arguments:\n{}\n{out}",
        world.calls()
    );
    assert!(out.contains("stand-in install ran"), "{out}");
    assert_eq!(
        fs::read_dir(&world.tmp).unwrap().count(),
        0,
        "the temporary directory is removed on exit"
    );
}

/// The script itself runs no `sudo`, and says so before anything else.
#[test]
fn it_says_first_that_it_runs_no_sudo_and_runs_none() {
    let world = World::new("nosudo", "Linux", "x86_64");
    world.release(X86);

    let output = world.run(&[]);
    let out = String::from_utf8_lossy(&output.stdout).to_string();
    let first = out.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    assert!(
        first.contains("sudo"),
        "the first line says it runs no sudo: {first:?}\n{out}"
    );
    assert!(
        !world.calls().contains("sudo argv"),
        "no sudo was run:\n{}",
        world.calls()
    );
}

#[test]
fn aarch64_and_arm64_pick_the_arm_release() {
    for machine in ["aarch64", "arm64"] {
        let world = World::new(machine, "Linux", machine);
        world.release(ARM);

        let output = world.run(&[]);
        assert_eq!(
            output.status.code(),
            Some(7),
            "{machine}: the arm asset was installed:\n{}",
            text(&output)
        );
        assert!(world.calls().contains("hulahoop argv: install"));
    }
}

/// A tarball that does not match its line in `SHA256SUMS` is never unpacked,
/// let alone run.
#[test]
fn a_checksum_mismatch_stops_before_anything_runs() {
    let world = World::new("badsum", "Linux", "x86_64");
    world.release(X86);
    let sums = fs::read_to_string(world.dist.join("SHA256SUMS")).unwrap();
    let flipped = if sums.starts_with('0') { "1" } else { "0" };
    fs::write(
        world.dist.join("SHA256SUMS"),
        format!("{flipped}{}", &sums[1..]),
    )
    .unwrap();

    let output = world.run(&[]);
    assert!(!output.status.success(), "{}", text(&output));
    assert!(
        !world.calls().contains("hulahoop argv"),
        "the unchecked binary did not run:\n{}",
        world.calls()
    );
}

#[test]
fn a_tarball_missing_from_sha256sums_stops_and_says_so() {
    let world = World::new("noline", "Linux", "x86_64");
    world.release(X86);
    world.release(ARM);
    let sums = fs::read_to_string(world.dist.join("SHA256SUMS")).unwrap();
    let kept: String = sums
        .lines()
        .filter(|l| !l.contains(X86))
        .map(|l| format!("{l}\n"))
        .collect();
    fs::write(world.dist.join("SHA256SUMS"), kept).unwrap();

    let output = world.run(&[]);
    let out = text(&output);
    assert!(!output.status.success(), "{out}");
    assert!(
        out.contains(X86),
        "the error names the missing asset:\n{out}"
    );
    assert!(
        !world.calls().contains("hulahoop argv"),
        "{}",
        world.calls()
    );
}

#[test]
fn an_unknown_machine_is_refused_naming_the_ubuntu_page() {
    let world = World::new("riscv", "Linux", "riscv64");
    world.release(X86);

    let output = world.run(&[]);
    let out = text(&output);
    assert!(!output.status.success(), "{out}");
    assert!(out.contains("docs/UBUNTU.md"), "{out}");
    assert!(
        !world.calls().contains("hulahoop argv"),
        "{}",
        world.calls()
    );
}

#[test]
fn a_machine_that_is_not_linux_is_refused() {
    let world = World::new("darwin", "Darwin", "arm64");
    world.release(ARM);

    let output = world.run(&[]);
    assert!(!output.status.success(), "{}", text(&output));
    assert!(
        !world.calls().contains("hulahoop argv"),
        "{}",
        world.calls()
    );
}

/// Where the release comes from when no `file://` directory is given: a pinned
/// version, else the latest one. A `curl` stand-in records the addresses.
#[test]
fn the_release_address_follows_hulahoop_version_then_latest() {
    let cases = [
        (
            Some("v9.9.9"),
            "https://github.com/theskilllab/hulahoop/releases/download/v9.9.9/",
        ),
        (
            None,
            "https://github.com/theskilllab/hulahoop/releases/latest/download/",
        ),
    ];
    for (version, base) in cases {
        let world = World::new("address", "Linux", "x86_64");
        executable(
            &world.bin.join("curl"),
            &format!(
                "#!/bin/sh\necho \"curl argv: $*\" >> '{}'\nexit 22\n",
                world.log.display()
            ),
        );
        let mut command = world.command(&[]);
        if let Some(version) = version {
            command.env("HULAHOOP_VERSION", version);
        }
        let output = command.output().expect("run scripts/install.sh");
        assert!(!output.status.success(), "the stand-in curl fails");
        let calls = world.calls();
        assert!(
            calls.contains(&format!("{base}{X86}")) || calls.contains(&format!("{base}SHA256SUMS")),
            "{version:?}: fetched from {base}:\n{calls}"
        );
        assert!(calls.contains("-fsSL"), "curl -fsSL:\n{calls}");
    }
}

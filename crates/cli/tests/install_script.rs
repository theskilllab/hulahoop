//! Acceptance tests for `scripts/install.sh`, the download script: it picks the
//! release for the machine, checks it against `SHA256SUMS`, and hands over to
//! the `hulahoop install` inside it.
//!
//! The release is a `file://` directory built here, as CI points the script at
//! the build under test. Its `hulahoop` is a stand-in that logs its argv, and
//! `uname`, `sudo` and (where the address is under test) `curl` are stand-ins
//! too, so nothing here needs root, a network or a particular machine.

use std::fs::Permissions;
use std::os::unix::fs::{symlink, PermissionsExt};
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

// The steps `hulahoop update` calls: `HULAHOOP_INSTALL_STEP=check|fetch|unpack`
// in `HULAHOOP_INSTALL_DIR`. A step leaves its files in the directory, runs no
// `hulahoop install`, prints nothing when it succeeds and one
// `hulahoop update: …` line when it fails.

const MAC: &str = "hulahoop-aarch64-apple-darwin.tar.gz";

/// The first match for `tool` on the real `PATH`, so a stand-in can call the
/// real program by its absolute path.
fn real(tool: &str) -> Option<PathBuf> {
    env::var("PATH")
        .unwrap_or_default()
        .split(':')
        .map(|dir| Path::new(dir).join(tool))
        .find(|path| path.is_file())
}

/// The names in a directory, sorted.
fn names(dir: &Path) -> Vec<String> {
    let mut found: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    found.sort();
    found
}

/// `SHA256SUMS` with the first digit of `name`'s line changed.
fn flip_line(sums: &str, name: &str) -> String {
    sums.lines()
        .map(|line| {
            if line.ends_with(name) {
                let flipped = if line.starts_with('0') { "1" } else { "0" };
                format!("{flipped}{}\n", &line[1..])
            } else {
                format!("{line}\n")
            }
        })
        .collect()
}

impl World {
    /// Writes the release's `VERSION` and lists it in `SHA256SUMS`.
    fn version(&self, text: &str) {
        fs::write(self.dist.join("VERSION"), text).unwrap();
        let sums = Command::new("sha256sum")
            .arg("VERSION")
            .current_dir(&self.dist)
            .output()
            .expect("run sha256sum");
        let mut listed = fs::read_to_string(self.dist.join("SHA256SUMS")).unwrap_or_default();
        listed.push_str(&String::from_utf8_lossy(&sums.stdout));
        fs::write(self.dist.join("SHA256SUMS"), listed).unwrap();
    }

    /// Puts a placeholder `SHA256SUMS.sig` on the release; nothing in the
    /// script reads its content.
    fn sign(&self) {
        fs::write(
            self.dist.join("SHA256SUMS.sig"),
            "untrusted comment: placeholder\n",
        )
        .unwrap();
    }

    /// A release for `asset` with `VERSION` and a signature: what `check`
    /// and `fetch` expect.
    fn signed_release(&self, asset: &str) {
        self.release(asset);
        self.version("0.5.0\n");
        self.sign();
    }

    /// The directory a step works in, created empty.
    fn work(&self) -> PathBuf {
        let dir = self.root.join("work");
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn step_command(&self, step: &str, dir: &Path, args: &[&str]) -> Command {
        let mut command = self.command(args);
        command
            .env("HULAHOOP_INSTALL_STEP", step)
            .env("HULAHOOP_INSTALL_DIR", dir)
            .env(
                "HULAHOOP_RELEASE_URL",
                format!("file://{}", self.dist.display()),
            );
        command
    }

    fn step(&self, step: &str, dir: &Path) -> Output {
        self.step_command(step, dir, &[])
            .output()
            .expect("run scripts/install.sh")
    }

    /// Puts a `curl` in front of the real one that logs its argv first.
    fn log_curl(&self) {
        let curl = real("curl").expect("curl on PATH");
        executable(
            &self.bin.join("curl"),
            &format!(
                "#!/bin/sh\necho \"curl argv: $*\" >> '{}'\nexec '{}' \"$@\"\n",
                self.log.display(),
                curl.display()
            ),
        );
    }
}

/// What every step promises about what it did not do.
fn assert_ran_nothing(world: &World, out: &str) {
    let calls = world.calls();
    assert!(
        !calls.contains("hulahoop argv"),
        "no install ran:\n{calls}\n{out}"
    );
    assert!(!calls.contains("sudo argv"), "no sudo ran:\n{calls}\n{out}");
    assert!(!out.contains("sudo"), "no sudo line:\n{out}");
    assert_eq!(
        fs::read_dir(&world.tmp).unwrap().count(),
        0,
        "a step makes no temporary directory"
    );
}

#[test]
fn check_leaves_version_sums_and_signature_and_no_asset() {
    let world = World::new("check", "Linux", "x86_64");
    world.signed_release(X86);
    world.log_curl();
    let dir = world.work();

    let output = world.step("check", &dir);
    let out = text(&output);
    assert_eq!(output.status.code(), Some(0), "{out}");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "",
        "a step prints nothing on success"
    );
    assert_eq!(names(&dir), ["SHA256SUMS", "SHA256SUMS.sig", "VERSION"]);
    assert_eq!(fs::read_to_string(dir.join("VERSION")).unwrap(), "0.5.0\n");
    assert!(
        !world.calls().contains(X86),
        "check downloads no asset:\n{}",
        world.calls()
    );
    assert_ran_nothing(&world, &out);
}

/// `check` needs no release for the machine, so it works on any of them.
#[test]
fn check_works_on_a_machine_no_release_is_built_for() {
    let world = World::new("checkany", "Darwin", "x86_64");
    world.signed_release(X86);
    let dir = world.work();

    let output = world.step("check", &dir);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output));
}

#[test]
fn check_fails_on_a_version_that_does_not_match_its_checksum() {
    let world = World::new("badversion", "Linux", "x86_64");
    world.signed_release(X86);
    fs::write(world.dist.join("VERSION"), "0.5.1\n").unwrap();
    let dir = world.work();

    let output = world.step("check", &dir);
    let out = String::from_utf8_lossy(&output.stderr).to_string();
    assert_eq!(output.status.code(), Some(1), "{}", text(&output));
    assert!(out.contains("hulahoop update: "), "{out}");
    assert!(out.contains("VERSION"), "the error names VERSION:\n{out}");
    assert_ran_nothing(&world, &out);
}

#[test]
fn check_on_a_release_without_a_signature_says_it_is_not_signed() {
    let world = World::new("unsigned", "Linux", "x86_64");
    world.release(X86);
    world.version("0.5.0\n");
    let dir = world.work();

    let output = world.step("check", &dir);
    let out = String::from_utf8_lossy(&output.stderr).to_string();
    assert_eq!(output.status.code(), Some(1), "{}", text(&output));
    assert!(
        out.contains("hulahoop update: this release is not signed"),
        "{out}"
    );
    assert!(out.contains("SHA256SUMS.sig"), "{out}");
}

#[test]
fn check_on_a_release_without_version_names_version() {
    let world = World::new("noversion", "Linux", "x86_64");
    world.release(X86);
    world.sign();
    let dir = world.work();

    let output = world.step("check", &dir);
    let out = String::from_utf8_lossy(&output.stderr).to_string();
    assert_eq!(output.status.code(), Some(1), "{}", text(&output));
    assert!(out.contains("hulahoop update: "), "{out}");
    assert!(out.contains("has no VERSION"), "{out}");
}

#[test]
fn fetch_leaves_the_asset_too() {
    let world = World::new("fetch", "Linux", "x86_64");
    world.signed_release(X86);
    let dir = world.work();

    let output = world.step("fetch", &dir);
    let out = text(&output);
    assert_eq!(output.status.code(), Some(0), "{out}");
    assert_eq!(String::from_utf8_lossy(&output.stdout), "");
    assert_eq!(
        names(&dir),
        ["SHA256SUMS", "SHA256SUMS.sig", "VERSION", X86]
    );
    assert!(!dir.join("release").exists(), "fetch unpacks nothing");
    assert_ran_nothing(&world, &out);
}

#[test]
fn fetch_fails_on_a_wrong_checksum_for_the_asset_and_unpacks_nothing() {
    let world = World::new("fetchbad", "Linux", "x86_64");
    world.signed_release(X86);
    let sums = fs::read_to_string(world.dist.join("SHA256SUMS")).unwrap();
    fs::write(world.dist.join("SHA256SUMS"), flip_line(&sums, X86)).unwrap();
    let dir = world.work();

    let output = world.step("fetch", &dir);
    let out = String::from_utf8_lossy(&output.stderr).to_string();
    assert_eq!(output.status.code(), Some(1), "{}", text(&output));
    assert!(out.contains("hulahoop update: "), "{out}");
    assert!(out.contains(X86), "the error names the asset:\n{out}");
    assert!(!dir.join("release").exists());
    assert_ran_nothing(&world, &out);
}

#[test]
fn unpack_after_fetch_gives_the_release_and_runs_nothing() {
    let world = World::new("unpack", "Linux", "x86_64");
    world.signed_release(X86);
    let dir = world.work();
    let fetched = world.step("fetch", &dir);
    assert_eq!(fetched.status.code(), Some(0), "{}", text(&fetched));

    let output = world.step("unpack", &dir);
    let out = text(&output);
    assert_eq!(output.status.code(), Some(0), "{out}");
    assert_eq!(String::from_utf8_lossy(&output.stdout), "");
    assert!(dir.join("release/hulahoop").is_file(), "{out}");
    assert!(dir.join("release/tools/jj").is_file(), "{out}");
    assert_ran_nothing(&world, &out);
}

#[test]
fn unpack_in_an_empty_directory_says_to_fetch_first() {
    let world = World::new("unpackempty", "Linux", "x86_64");
    world.signed_release(X86);
    let dir = world.work();

    let output = world.step("unpack", &dir);
    let out = String::from_utf8_lossy(&output.stderr).to_string();
    assert_eq!(output.status.code(), Some(1), "{}", text(&output));
    assert!(out.contains("hulahoop update: "), "{out}");
    assert!(out.contains(X86), "{out}");
    assert!(out.contains("fetch step"), "{out}");
    assert!(!dir.join("release").exists());
}

/// In a step a Mac on Apple silicon is a machine a release is built for;
/// without a step the script still refuses it (tested above).
#[test]
fn a_step_on_a_mac_on_arm64_fetches_the_mac_asset() {
    let world = World::new("macstep", "Darwin", "arm64");
    world.signed_release(MAC);
    let dir = world.work();

    let output = world.step("fetch", &dir);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output));
    assert!(dir.join(MAC).is_file(), "{:?}", names(&dir));
}

#[test]
fn a_step_on_an_intel_mac_is_refused() {
    let world = World::new("intelmac", "Darwin", "x86_64");
    world.signed_release(MAC);
    let dir = world.work();

    let output = world.step("fetch", &dir);
    let out = String::from_utf8_lossy(&output.stderr).to_string();
    assert_eq!(output.status.code(), Some(1), "{}", text(&output));
    assert!(
        out.contains("hulahoop update: no release is built for a Mac on x86_64"),
        "{out}"
    );
    assert!(!dir.join(MAC).exists());
}

/// Each refusal of how a step was called comes before any download.
#[test]
fn a_bad_directory_an_unknown_step_or_an_argument_is_refused_before_any_download() {
    let world = World::new("refusals", "Linux", "x86_64");
    world.signed_release(X86);
    world.log_curl();
    let dir = world.work();
    let file = world.root.join("a-file");
    fs::write(&file, "").unwrap();
    let missing = world.root.join("missing");

    let cases: [(&str, &Path, &[&str], &str); 4] = [
        (
            "check",
            &missing,
            &[],
            "HULAHOOP_INSTALL_DIR is not a directory: ",
        ),
        (
            "check",
            &file,
            &[],
            "HULAHOOP_INSTALL_DIR is not a directory: ",
        ),
        (
            "install",
            &dir,
            &[],
            "unknown step install; one of check, fetch, unpack",
        ),
        (
            "check",
            &dir,
            &["--port", "9100"],
            "a step takes no arguments",
        ),
    ];
    for (step, at, args, refusal) in cases {
        let output = world
            .step_command(step, at, args)
            .output()
            .expect("run scripts/install.sh");
        let out = String::from_utf8_lossy(&output.stderr).to_string();
        assert_eq!(
            output.status.code(),
            Some(1),
            "{step} {at:?} {args:?}:\n{out}"
        );
        assert!(
            out.contains(&format!("hulahoop update: {refusal}")),
            "{step} {at:?} {args:?}:\n{out}"
        );
    }
    assert!(
        !world.calls().contains("curl argv"),
        "nothing was downloaded:\n{}",
        world.calls()
    );
    assert!(!missing.exists(), "the missing directory is not made");
    assert_eq!(names(&dir), Vec::<String>::new());
}

/// A Mac has `shasum` and no `sha256sum`. The `PATH` here holds only the
/// tools the script uses, with a `shasum` stand-in that logs its argv and
/// hands the rest to the real `sha256sum`.
#[test]
fn a_machine_without_sha256sum_checks_with_shasum() {
    let world = World::new("shasum", "Linux", "x86_64");
    world.signed_release(X86);
    let dir = world.work();
    let tools = world.root.join("tools");
    fs::create_dir_all(&tools).unwrap();
    for tool in [
        "bash", "curl", "awk", "tar", "gzip", "mkdir", "cat", "rm", "mktemp", "env", "dirname",
        "basename", "grep", "sed", "head", "tr", "cut", "ls", "printf", "test",
    ] {
        if let Some(path) = real(tool) {
            symlink(path, tools.join(tool)).unwrap();
        }
    }
    symlink(world.bin.join("uname"), tools.join("uname")).unwrap();
    let bash = real("bash").expect("bash on PATH");
    let sha256sum = real("sha256sum").expect("sha256sum on PATH");
    executable(
        &tools.join("shasum"),
        &format!(
            "#!{}\necho \"shasum argv: $*\" >> '{}'\n[ \"$1\" = -a ] && [ \"$2\" = 256 ] || exit 64\nshift 2\nexec '{}' \"$@\"\n",
            bash.display(),
            world.log.display(),
            sha256sum.display()
        ),
    );

    let output = Command::new(&bash)
        .arg(repo_root().join("scripts/install.sh"))
        .env_clear()
        .env("PATH", &tools)
        .env("TMPDIR", &world.tmp)
        .env("HOME", world.root.join("home"))
        .env("HULAHOOP_INSTALL_STEP", "check")
        .env("HULAHOOP_INSTALL_DIR", &dir)
        .env(
            "HULAHOOP_RELEASE_URL",
            format!("file://{}", world.dist.display()),
        )
        .output()
        .expect("run scripts/install.sh");
    assert_eq!(output.status.code(), Some(0), "{}", text(&output));
    assert!(
        world.calls().contains("shasum argv: -a 256"),
        "shasum was called with -a 256:\n{}",
        world.calls()
    );
}

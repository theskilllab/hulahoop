//! An unpacked binary replaced on real files in a temporary directory: what
//! is kept, what is put back, and the `up` that is asked to restart.

use crate::update::unpacked::Unpacked;
use std::fs;
use std::fs::Permissions;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};
use tempfile::TempDir;

/// An install directory with `hulahoop` and `tools/jj`, a release beside it
/// and a data directory.
struct Dirs {
    _root: TempDir,
    install: PathBuf,
    release: PathBuf,
    data: PathBuf,
}

impl Dirs {
    fn new(release_tools: bool) -> Dirs {
        let root = TempDir::new().unwrap();
        let install = root.path().join("install");
        let release = root.path().join("release");
        let data = root.path().join("data");
        for dir in [&install, &release, &data] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::create_dir_all(install.join("tools")).unwrap();
        fs::write(install.join("hulahoop"), "old").unwrap();
        fs::write(install.join("tools/jj"), "old jj").unwrap();
        fs::write(release.join("hulahoop"), "new").unwrap();
        if release_tools {
            fs::create_dir_all(release.join("tools")).unwrap();
            fs::write(release.join("tools/jj"), "new jj").unwrap();
        }
        Dirs {
            _root: root,
            install,
            release,
            data,
        }
    }

    fn unpacked(&self) -> Unpacked {
        Unpacked::new(self.install.join("hulahoop"), self.data.clone())
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.install.join(name)).unwrap_or_default()
    }

    fn has(&self, name: &str) -> bool {
        self.install.join(name).exists()
    }
}

#[test]
fn back_up_and_swap_replace_the_binary_and_tools_and_keep_the_old_ones() {
    let dirs = Dirs::new(true);
    let mut unpacked = dirs.unpacked();

    unpacked.back_up(&dirs.release, None).unwrap();
    assert_eq!(dirs.read("hulahoop"), "old", "back_up replaces nothing");
    assert!(unpacked.swap());

    assert_eq!(dirs.read("hulahoop"), "new");
    assert_eq!(dirs.read("hulahoop.previous"), "old");
    assert_eq!(dirs.read("tools/jj"), "new jj");
    assert_eq!(dirs.read("tools.previous/jj"), "old jj");
    assert!(!dirs.has("hulahoop.new") && !dirs.has("tools.new"));
    assert!(!unpacked.restarting(), "no up was running");

    assert!(unpacked.put_back());
    assert_eq!(dirs.read("hulahoop"), "old");
    assert_eq!(dirs.read("tools/jj"), "old jj");
    assert!(!dirs.has("hulahoop.previous") && !dirs.has("tools.previous"));
    assert!(!unpacked.restarting());
}

#[test]
fn a_release_without_tools_leaves_the_tools_alone() {
    let dirs = Dirs::new(false);
    let mut unpacked = dirs.unpacked();

    unpacked.back_up(&dirs.release, None).unwrap();
    assert!(unpacked.swap());

    assert_eq!(dirs.read("hulahoop"), "new");
    assert_eq!(dirs.read("tools/jj"), "old jj");
    assert!(!dirs.has("tools.previous"));
    assert!(unpacked.put_back());
    assert_eq!(dirs.read("tools/jj"), "old jj");
}

#[test]
fn leftovers_of_an_earlier_try_are_removed() {
    let dirs = Dirs::new(false);
    fs::write(dirs.install.join("hulahoop.new"), "stale new").unwrap();
    fs::write(dirs.install.join("hulahoop.previous"), "stale previous").unwrap();
    fs::create_dir_all(dirs.install.join("tools.new")).unwrap();
    fs::create_dir_all(dirs.install.join("tools.previous")).unwrap();
    let mut unpacked = dirs.unpacked();

    unpacked.back_up(&dirs.release, None).unwrap();

    assert_eq!(dirs.read("hulahoop.new"), "new");
    assert_eq!(dirs.read("hulahoop.previous"), "old");
    assert!(!dirs.has("tools.new") && !dirs.has("tools.previous"));
}

#[test]
fn a_failed_back_up_leaves_no_temporary_name() {
    let dirs = Dirs::new(false);
    fs::remove_file(dirs.release.join("hulahoop")).unwrap();
    let mut unpacked = dirs.unpacked();

    assert!(unpacked.back_up(&dirs.release, None).is_err());

    assert!(!dirs.has("hulahoop.new"));
    assert_eq!(dirs.read("hulahoop"), "old");
}

#[test]
fn a_live_server_no_up_started_is_refused() {
    let dirs = Dirs::new(false);
    let (mut up, server) = up_and_server();
    let unpacked = dirs.unpacked();

    let refused = unpacked.ready(Some(i64::from(server)));

    stop(&mut up, server);
    let error = format!("{:#}", refused.expect_err("refused"));
    assert!(error.contains("hulahoop up did not start"), "{error}");
}

#[test]
fn swap_signals_up_and_put_back_restarts_nothing_once_it_is_gone() {
    let dirs = Dirs::new(false);
    let (mut up, server) = up_and_server();
    fs::write(dirs.data.join("up.pid"), up.id().to_string()).unwrap();
    let mut unpacked = dirs.unpacked();
    unpacked.ready(Some(i64::from(server))).unwrap();

    unpacked
        .back_up(&dirs.release, Some(i64::from(server)))
        .unwrap();
    let swapped = unpacked.swap();
    let restarting = unpacked.restarting();
    let gone = exits_within(&mut up, Duration::from_secs(10));

    let put_back = unpacked.put_back();
    stop(&mut up, server);
    assert!(swapped && restarting, "the swap asked up to restart");
    assert!(gone, "SIGUSR1 reached the sh standing in for up");
    assert!(put_back);
    assert_eq!(dirs.read("hulahoop"), "old");
    assert!(!unpacked.restarting(), "no up is left to restart");
}

/// A `sh` standing in for `up`, and the `sleep` it started standing in for
/// its server. `sh` ends on `SIGUSR1`.
fn up_and_server() -> (Child, u32) {
    let mut up = Command::new("sh")
        .args(["-c", "sleep 60 & echo $!; wait"])
        .stdout(Stdio::piped())
        .spawn()
        .expect("start sh");
    let mut line = String::new();
    let stdout = up.stdout.take().unwrap();
    BufReader::new(stdout).read_line(&mut line).unwrap();
    (up, line.trim().parse().expect("the sleep's pid"))
}

fn exits_within(child: &mut Child, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    while Instant::now() < deadline {
        if child.try_wait().unwrap().is_some() {
            return true;
        }
        thread::sleep(Duration::from_millis(50));
    }
    false
}

fn stop(up: &mut Child, server: u32) {
    let _ = Command::new("kill").arg(server.to_string()).status();
    let _ = up.kill();
    let _ = up.wait();
}

#[test]
fn a_directory_that_cannot_be_written_is_refused() {
    let dirs = Dirs::new(false);
    set_mode(&dirs.install, 0o555);
    let writable = fs::write(dirs.install.join("probe"), "").is_ok();
    let ready = dirs.unpacked().ready(None);
    set_mode(&dirs.install, 0o755);
    if writable {
        // Root writes anyway.
        return;
    }
    let error = format!("{:#}", ready.expect_err("refused"));
    assert!(error.contains("cannot be written"), "{error}");
}

fn set_mode(dir: &Path, mode: u32) {
    fs::set_permissions(dir, Permissions::from_mode(mode)).unwrap();
}

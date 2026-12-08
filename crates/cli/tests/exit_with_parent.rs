//! `HULAHOOP_EXIT_WITH_PARENT`: a `serve` started by the desktop app ends when
//! the app is gone, and only the process whose parent the variable names does.
//! A shell stands in for the app here.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};
use std::{env, fs, process};

fn temp_dir(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = env::temp_dir().join(format!(
        "hulahoop-exit-with-parent-{tag}-{}-{}",
        process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Runs `sh`, which starts `hulahoop serve` in the background with
/// `HULAHOOP_EXIT_WITH_PARENT` set to `parent` (`$$` is the shell itself),
/// waits until the server is up and then ends. Returns the server's PID.
fn serve_from_a_shell_that_ends(data: &Path, parent: &str) -> u32 {
    let script = format!(
        r#"HULAHOOP_EXIT_WITH_PARENT={parent} HULAHOOP_DATA="$2" "$1" serve --data-dir "$2" >/dev/null 2>&1 &
echo $!
i=0
while [ ! -f "$2/connection.json" ] && [ $i -lt 300 ]; do sleep 0.1; i=$((i+1)); done"#
    );
    let output = Command::new("sh")
        .arg("-c")
        .arg(script)
        .arg("sh")
        .arg(env!("CARGO_BIN_EXE_hulahoop"))
        .arg(data)
        .output()
        .expect("run sh");
    assert!(
        data.join("connection.json").exists(),
        "the server never came up: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse()
        .expect("the shell printed the server's PID")
}

/// A zombie still answers `kill -0`, so a process counts as alive only when it
/// is listed in a state other than `Z`. Linux has `/proc` and may lack `ps`.
fn alive(pid: u32) -> bool {
    let state = if Path::new("/proc").is_dir() {
        let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
            return false;
        };
        stat.rsplit_once(") ")
            .map(|(_, rest)| rest.to_string())
            .unwrap_or_default()
    } else {
        let output = Command::new("ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .output()
            .expect("run ps");
        String::from_utf8_lossy(&output.stdout).into_owned()
    };
    let state = state.trim();
    !state.is_empty() && !state.starts_with('Z')
}

fn stop(pid: u32) {
    let _ = Command::new("kill").arg(pid.to_string()).status();
}

#[test]
fn a_server_ends_soon_after_the_parent_it_was_told_to_follow() {
    let data = temp_dir("follows");
    let pid = serve_from_a_shell_that_ends(&data, "$$");
    let deadline = Instant::now() + Duration::from_secs(10);
    while alive(pid) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(200));
    }
    let still = alive(pid);
    stop(pid);
    let _ = fs::remove_dir_all(&data);
    assert!(!still, "the server {pid} outlived its parent by 10s");
}

#[test]
fn a_server_told_to_follow_a_process_that_is_not_its_parent_keeps_running() {
    let data = temp_dir("not-parent");
    let pid = serve_from_a_shell_that_ends(&data, "1");
    thread::sleep(Duration::from_secs(5));
    let still = alive(pid);
    stop(pid);
    let _ = fs::remove_dir_all(&data);
    assert!(
        still,
        "the server {pid} ended though the PID it was given is not its parent"
    );
}

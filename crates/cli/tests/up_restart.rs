//! `hulahoop up` restarts itself on `SIGUSR1`: it stops its server and its
//! runner, and `exec`s the binary it was started from, so it keeps its process
//! id. It writes `<data dir>/up.pid` while its server is up and removes it
//! when it ends.

#[path = "support/up.rs"]
mod up;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use std::{env, fs, process};
use tokio::time;
use up::Started;

fn temp_dir(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = env::temp_dir().join(format!(
        "hulahoop-up-restart-{tag}-{}-{}",
        process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A real `up`, sent `SIGUSR1`, comes back with the same process id, a new
/// server that answers and its `up.pid` written again; after `SIGTERM` it
/// leaves neither `up.pid` nor the connection file behind.
#[tokio::test(flavor = "multi_thread")]
async fn up_sent_sigusr1_comes_back_with_the_same_pid_and_a_server_that_answers() {
    let root = temp_dir("usr1");
    let data = root.join("data");
    fs::create_dir_all(&data).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_hulahoop"));
    command
        .arg("up")
        .arg("--data-dir")
        .arg(&data)
        .arg("--port")
        .arg(up::free_port().to_string())
        .env("HULAHOOP_DATA", &data)
        .env("HOME", root.join("home"));
    let mut started = Started::spawn(command, &root.join("up.log"));
    let pid = started.pid();

    assert!(
        up::answers(&data).await,
        "up's server answers:\n{}",
        started.output()
    );
    assert!(
        up::up_pid_becomes(&data, pid),
        "up.pid holds up's process id once its server is ready (it holds {:?}):\n{}",
        up::up_pid(&data),
        started.output()
    );
    let first = up::server_pid(&data).expect("the connection file names a server");

    assert!(up::kill("USR1", pid), "SIGUSR1 reaches up");
    let restarted = wait_for_new_server(&data, first).await;
    assert!(
        started.running(),
        "up did not exit on SIGUSR1:\n{}",
        started.output()
    );
    let second = restarted.unwrap_or_else(|| {
        panic!(
            "the connection file names a new server within 60 s:\n{}",
            started.output()
        )
    });
    assert_ne!(second, first, "a different server process");
    assert!(
        up::up_pid_becomes(&data, pid),
        "up.pid holds the same process id after the restart:\n{}",
        started.output()
    );
    assert!(
        up::answers(&data).await,
        "the restarted server answers GET /internal/update:\n{}",
        started.output()
    );
    assert!(started.running(), "up is still the same process");

    assert!(up::kill("TERM", pid), "SIGTERM reaches up");
    assert!(
        started.exits_within(Duration::from_secs(30)),
        "up stops on SIGTERM:\n{}",
        started.output()
    );
    assert!(
        !data.join("up.pid").exists(),
        "up.pid is gone after up stops"
    );
    assert!(
        !data.join("connection.json").exists(),
        "connection.json is gone after up stops"
    );
    drop(started);
    let _ = fs::remove_dir_all(&root);
}

/// The process id of a server other than `old` that the connection file on
/// `data` names, waiting at most `up::READY`.
async fn wait_for_new_server(data: &Path, old: u32) -> Option<u32> {
    let deadline = Instant::now() + up::READY;
    while Instant::now() < deadline {
        if let Some(pid) = up::server_pid(data) {
            if pid != old && up::status(data).await.is_some() {
                return Some(pid);
            }
        }
        time::sleep(Duration::from_millis(200)).await;
    }
    None
}

use super::*;
use crate::client::Connection;
use std::process::Command as StdCommand;
use std::time::Instant;
use std::{env, fs, iter};
use tokio::net::TcpListener;
use tokio::time;

#[test]
fn an_unchanged_diff_is_sent_once() {
    let mut tracker = LiveDiffTracker::default();
    assert_eq!(tracker.changed("a\n").as_deref(), Some("a\n"));
    assert_eq!(tracker.changed("a\n"), None);
    assert_eq!(tracker.changed("a\nb\n").as_deref(), Some("a\nb\n"));
    assert_eq!(tracker.changed("a\nb\n"), None);
}

#[test]
fn a_failed_send_is_tried_again() {
    let mut tracker = LiveDiffTracker::default();
    assert!(tracker.changed("a\n").is_some());
    tracker.forget();
    assert!(tracker.changed("a\n").is_some());
}

#[test]
fn a_diff_is_capped_at_a_file_boundary() {
    let mut tracker = LiveDiffTracker::default();
    let limit = hulahoop_core::LIVE_DIFF_BYTE_LIMIT;
    let small = "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -0,0 +1 @@\n+a\n";
    let big: String =
        iter::once("diff --git a/b b/b\n--- a/b\n+++ b/b\n@@ -0,0 +1 @@\n".to_string())
            .chain((0..limit / 8).map(|i| format!("+{i:07}\n")))
            .collect();
    let sent = tracker.changed(&format!("{small}{big}")).unwrap();
    assert_eq!(sent, small);
    // Growth inside the file past the cap changes nothing a watcher would see.
    assert_eq!(tracker.changed(&format!("{small}{big}+more\n")), None);
}

fn run(dir: &Path, program: &str, args: &[&str]) -> String {
    let out = StdCommand::new(program)
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .env("JJ_USER", "t")
        .env("JJ_EMAIL", "t@t")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{program} {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).to_string()
}

/// A checkout made the way the runner makes one — a colocated clone, then
/// `jj workspace add` — is readable by git, and its live diff shows edits,
/// deletions, jj commits made since the base, and files nobody added.
#[tokio::test]
async fn a_workspace_checkout_diffs_with_git_including_untracked_files() {
    let root = env::temp_dir().join(format!("hh-live-{}", uuid::Uuid::now_v7()));
    let origin = root.join("origin");
    fs::create_dir_all(&origin).unwrap();
    run(&origin, "git", &["init", "-q", "-b", "main"]);
    fs::write(origin.join("a.txt"), "a\n").unwrap();
    fs::write(origin.join("b.txt"), "b\n").unwrap();
    fs::write(origin.join(".gitignore"), "ignored.txt\n").unwrap();
    run(&origin, "git", &["add", "-A"]);
    run(&origin, "git", &["commit", "-qm", "init"]);
    run(
        &root,
        "jj",
        &["git", "clone", "--colocate", "origin", "mirror"],
    );
    let mirror = root.join("mirror");
    let checkout = root.join("checkout");
    run(
        &mirror,
        "jj",
        &[
            "workspace",
            "add",
            &checkout.to_string_lossy(),
            "--name",
            "live",
            "-r",
            "main",
        ],
    );
    let base = run(
        &mirror,
        "jj",
        &["log", "-r", "main", "--no-graph", "-T", "commit_id"],
    );

    // The runner's checkout is colocated: git can read it.
    run(&checkout, "git", &["rev-parse", "--show-toplevel"]);
    let source = LiveDiffSource::new(&checkout, &base, None)
        .await
        .expect("git reads the checkout");
    assert_eq!(source.take().await.unwrap(), "");

    fs::write(checkout.join("a.txt"), "changed\n").unwrap();
    fs::remove_file(checkout.join("b.txt")).unwrap();
    fs::create_dir_all(checkout.join("d")).unwrap();
    fs::write(checkout.join("d/new.txt"), "new\n").unwrap();
    fs::write(checkout.join("ignored.txt"), "secret\n").unwrap();
    let patch = source.take().await.unwrap();
    assert!(patch.contains("diff --git a/a.txt b/a.txt"), "{patch}");
    assert!(patch.contains("+changed"), "{patch}");
    assert!(patch.contains("deleted file mode"), "{patch}");
    assert!(
        patch.contains("diff --git a/d/new.txt b/d/new.txt"),
        "{patch}"
    );
    assert!(patch.contains("new file mode"), "{patch}");
    assert!(patch.contains("+new"), "{patch}");
    assert!(!patch.contains("ignored.txt"), "{patch}");

    // The agent commits with jj, then keeps editing: both still show.
    run(&checkout, "jj", &["commit", "-m", "wip"]);
    fs::write(checkout.join("d/new.txt"), "new\nmore\n").unwrap();
    fs::write(checkout.join("later.txt"), "later\n").unwrap();
    let patch = source.take().await.unwrap();
    assert!(patch.contains("+changed"), "{patch}");
    assert!(patch.contains("+more"), "{patch}");
    assert!(
        patch.contains("diff --git a/later.txt b/later.txt"),
        "{patch}"
    );

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a_checkout_git_cannot_read_has_no_live_diff() {
    let root = env::temp_dir().join(format!("hh-live-none-{}", uuid::Uuid::now_v7()));
    fs::create_dir_all(&root).unwrap();
    assert!(LiveDiffSource::new(&root, "0123456789abcdef", None)
        .await
        .is_none());
    let _ = fs::remove_dir_all(&root);
}

/// The live diff runs beside the run loop: a server that never answers
/// holds up neither the caller nor the next heartbeat, and dropping the
/// task stops it.
#[tokio::test]
async fn a_stuck_live_diff_does_not_hold_up_the_run() {
    // A server that accepts the connection and never answers.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let accepted = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((socket, _)) = listener.accept().await {
            held.push(socket);
        }
    });
    let root = env::temp_dir().join(format!("hh-live-stuck-{}", uuid::Uuid::now_v7()));
    fs::create_dir_all(&root).unwrap();
    run(&root, "git", &["init", "-q", "-b", "main"]);
    fs::write(root.join("a.txt"), "a\n").unwrap();
    run(&root, "git", &["add", "-A"]);
    run(&root, "git", &["commit", "-qm", "init"]);
    let base = run(&root, "git", &["rev-parse", "HEAD"]);
    fs::write(root.join("a.txt"), "b\n").unwrap();
    let source = LiveDiffSource::new(&root, &base, None).await.unwrap();
    let connection = Connection::remote(&format!("http://{address}"), "token", root.clone());
    let client = Client::new(&connection).unwrap();

    let task = spawn(
        client,
        "run".into(),
        source,
        Duration::from_millis(10),
        Duration::from_secs(60),
    );
    // The "heartbeat" keeps its schedule while the send hangs.
    let started = Instant::now();
    let mut beats = 0;
    let mut ticker = time::interval(Duration::from_millis(20));
    while beats < 10 {
        ticker.tick().await;
        beats += 1;
    }
    assert!(started.elapsed() < Duration::from_secs(2));
    let stopper = task.0.abort_handle();
    assert!(!stopper.is_finished());
    drop(task);
    time::sleep(Duration::from_millis(50)).await;
    assert!(stopper.is_finished(), "dropping the task stops it");
    accepted.abort();
    let _ = fs::remove_dir_all(&root);
}

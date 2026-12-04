use crate::vcs::Vcs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

fn jj(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("jj")
        .args(args)
        .args(["--config", "user.name=t", "--config", "user.email=t@t"])
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "jj {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A repository with one commit, `main` on it, and a failed attempt's
/// working copy on top that added `half.txt`. Returns the directory and the
/// attempt's commit.
fn with_an_unfinished_attempt(tag: &str) -> (PathBuf, String) {
    let dir = env::temp_dir().join(format!("hh-unfinished-{tag}-{}", uuid::Uuid::now_v7()));
    fs::create_dir_all(&dir).unwrap();
    jj(&dir, &["git", "init"]);
    fs::write(dir.join("a.txt"), "one\n").unwrap();
    jj(&dir, &["commit", "-m", "base"]);
    jj(&dir, &["bookmark", "create", "main", "-r", "@-"]);
    fs::write(dir.join("half.txt"), "half the work\n").unwrap();
    jj(&dir, &["describe", "-m", "half"]);
    let attempt = jj(&dir, &["log", "--no-graph", "-r", "@", "-T", "commit_id"]);
    (dir, attempt)
}

/// The next attempt starts on the published head with the failed one's
/// changes in its working copy, as its own.
#[test]
fn the_next_attempt_starts_with_what_the_failed_one_changed() {
    let (dir, attempt) = with_an_unfinished_attempt("taken");
    jj(&dir, &["new", "main"]);
    assert!(!dir.join("half.txt").exists());
    let vcs = Vcs::detect(&dir).unwrap();

    assert!(vcs.take_unfinished(&dir, &attempt).unwrap());

    assert_eq!(
        fs::read_to_string(dir.join("half.txt")).unwrap(),
        "half the work\n"
    );
    assert_eq!(vcs.changed_paths(&dir, "main").unwrap(), ["half.txt"]);
    let _ = fs::remove_dir_all(dir);
}

/// A base that moved since the failed attempt is kept: the changes land on
/// top of it.
#[test]
fn the_changes_land_on_a_base_that_moved() {
    let (dir, attempt) = with_an_unfinished_attempt("moved");
    jj(&dir, &["new", "main"]);
    fs::write(dir.join("a.txt"), "two\n").unwrap();
    jj(&dir, &["commit", "-m", "newer base"]);
    jj(&dir, &["bookmark", "set", "main", "-r", "@-"]);
    let vcs = Vcs::detect(&dir).unwrap();

    assert!(vcs.take_unfinished(&dir, &attempt).unwrap());

    assert_eq!(fs::read_to_string(dir.join("a.txt")).unwrap(), "two\n");
    assert!(dir.join("half.txt").exists());
    assert_eq!(vcs.changed_paths(&dir, "main").unwrap(), ["half.txt"]);
    let _ = fs::remove_dir_all(dir);
}

/// A commit the working copy already stands on, or one that is not there,
/// brings nothing over and leaves the working copy alone.
#[test]
fn nothing_is_taken_from_a_commit_already_underneath_or_missing() {
    let (dir, attempt) = with_an_unfinished_attempt("none");
    jj(&dir, &["new", &attempt]);
    let vcs = Vcs::detect(&dir).unwrap();

    assert!(!vcs.take_unfinished(&dir, &attempt).unwrap());
    let missing = "0123456789abcdef0123456789abcdef01234567";
    assert!(!vcs.take_unfinished(&dir, missing).unwrap_or(false));
    assert!(vcs.changed_paths(&dir, &attempt).unwrap().is_empty());
    let _ = fs::remove_dir_all(dir);
}

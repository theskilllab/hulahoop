//! `Vcs::published_ahead`: whether GitHub's copy of a task's branch holds
//! commits on top of the head Hulahoop keeps. "GitHub" is a local repository
//! the mirror was cloned from, as `origin`.

use crate::vcs::Vcs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};
use uuid::Uuid;

const BRANCH: &str = "hul-7-widget";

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

fn commit_of(dir: &Path, revision: &str) -> String {
    jj(
        dir,
        &["log", "--no-graph", "-r", revision, "-T", "commit_id"],
    )
}

/// An origin with `main` and the task's branch one commit on top of it, and
/// a mirror cloned from it. Returns the scratch directory, origin, the mirror
/// and the head the branch names in both.
fn origin_and_mirror(tag: &str) -> (PathBuf, PathBuf, PathBuf, String) {
    let scratch = env::temp_dir().join(format!("hh-published-{tag}-{}", Uuid::now_v7()));
    let origin = scratch.join("origin");
    let mirror = scratch.join("mirror");
    fs::create_dir_all(&origin).unwrap();
    jj(&origin, &["git", "init", "--colocate"]);
    fs::write(origin.join("readme.txt"), "a widget shop\n").unwrap();
    jj(&origin, &["commit", "-m", "base"]);
    jj(&origin, &["bookmark", "create", "main", "-r", "@-"]);
    fs::write(origin.join("widget.txt"), "a blue widget\n").unwrap();
    jj(&origin, &["commit", "-m", "the task's work"]);
    jj(&origin, &["bookmark", "create", BRANCH, "-r", "@-"]);
    let head = commit_of(&origin, BRANCH);
    jj(
        &scratch,
        &[
            "git",
            "clone",
            "--colocate",
            &origin.to_string_lossy(),
            &mirror.to_string_lossy(),
        ],
    );
    (scratch, origin, mirror, head)
}

/// What "Update branch" on GitHub does: `main` gains a commit and the
/// branch gains a merge of it. Returns the merge commit.
fn update_branch_on_origin(origin: &Path) -> String {
    jj(origin, &["new", "main", "-m", "newer base"]);
    fs::write(origin.join("readme.txt"), "a widget shop, open late\n").unwrap();
    jj(origin, &["bookmark", "set", "main", "-r", "@"]);
    jj(
        origin,
        &["new", BRANCH, "main", "-m", "Merge main into the branch"],
    );
    jj(origin, &["bookmark", "set", BRANCH, "-r", "@"]);
    let merge = commit_of(origin, BRANCH);
    jj(origin, &["new"]);
    merge
}

#[test]
fn a_branch_ahead_by_a_merge_gives_the_merge() {
    let (scratch, origin, mirror, head) = origin_and_mirror("ahead");
    let merge = update_branch_on_origin(&origin);
    jj(&mirror, &["git", "fetch"]);
    let vcs = Vcs::detect(&mirror).unwrap();

    assert_eq!(vcs.published_ahead(BRANCH, &head), Some(merge));
    let _ = fs::remove_dir_all(scratch);
}

#[test]
fn a_branch_equal_to_the_head_gives_nothing() {
    let (scratch, _origin, mirror, head) = origin_and_mirror("equal");
    let vcs = Vcs::detect(&mirror).unwrap();

    assert_eq!(vcs.published_ahead(BRANCH, &head), None);
    let _ = fs::remove_dir_all(scratch);
}

/// The remote branch and the head each have a commit the other lacks.
#[test]
fn a_diverged_branch_gives_nothing() {
    let (scratch, origin, mirror, head) = origin_and_mirror("diverged");
    update_branch_on_origin(&origin);
    jj(&mirror, &["git", "fetch"]);
    jj(&mirror, &["new", &head, "-m", "the next turn's work"]);
    fs::write(mirror.join("gadget.txt"), "a red gadget\n").unwrap();
    let newer_head = commit_of(&mirror, "@");
    jj(&mirror, &["new"]);
    let vcs = Vcs::detect(&mirror).unwrap();

    assert_eq!(vcs.published_ahead(BRANCH, &newer_head), None);
    let _ = fs::remove_dir_all(scratch);
}

#[test]
fn a_branch_origin_does_not_have_gives_nothing() {
    let (scratch, _origin, mirror, head) = origin_and_mirror("missing");
    let vcs = Vcs::detect(&mirror).unwrap();

    assert_eq!(vcs.published_ahead("hul-8-no-such-branch", &head), None);
    assert_eq!(vcs.published_ahead("", &head), None);
    let _ = fs::remove_dir_all(scratch);
}

#[test]
fn an_unknown_head_gives_nothing() {
    let (scratch, origin, mirror, _head) = origin_and_mirror("unknown");
    update_branch_on_origin(&origin);
    jj(&mirror, &["git", "fetch"]);
    let vcs = Vcs::detect(&mirror).unwrap();

    let unknown = "0123456789abcdef0123456789abcdef01234567";
    assert_eq!(vcs.published_ahead(BRANCH, unknown), None);
    assert_eq!(vcs.published_ahead(BRANCH, ""), None);
    let _ = fs::remove_dir_all(scratch);
}

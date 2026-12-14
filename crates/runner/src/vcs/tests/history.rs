//! `Vcs::base_line`, `Vcs::tags` and the slice a fetch reports, on a mirror
//! cloned with jj from a local origin, as the runner clones one.

use crate::vcs::history::{slice, HistoryHead};
use crate::vcs::Vcs;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};
use uuid::Uuid;

fn run(dir: &Path, program: &str, args: &[&str]) -> String {
    let mut command = Command::new(program);
    if program == "git" {
        command.args(["-c", "user.name=t", "-c", "user.email=t@t"]);
    }
    command.args(args);
    if program == "jj" {
        command.args(["--config", "user.name=t", "--config", "user.email=t@t"]);
    }
    let out = command.current_dir(dir).output().unwrap();
    assert!(
        out.status.success(),
        "{program} {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn jj(dir: &Path, args: &[&str]) -> String {
    run(dir, "jj", args)
}

fn git(dir: &Path, args: &[&str]) -> String {
    run(dir, "git", args)
}

fn commit_of(dir: &Path, revision: &str) -> String {
    jj(
        dir,
        &["log", "--no-graph", "-r", revision, "-T", "commit_id"],
    )
}

/// A commit with `message` on top of `parents`, changing `file`.
fn commit(dir: &Path, parents: &[&str], file: &str, message: &str) -> String {
    let mut args = vec!["new"];
    args.extend_from_slice(parents);
    args.extend_from_slice(&["-m", message]);
    jj(dir, &args);
    fs::write(dir.join(file), format!("{message}\n")).unwrap();
    let id = commit_of(dir, "@");
    jj(dir, &["new"]);
    id
}

/// The commits of an origin whose `main` went root, base, a fix, then a merge
/// of a side branch, so the side branch's commit is not on the line.
struct Origin {
    scratch: PathBuf,
    origin: PathBuf,
    root: String,
    fix: String,
    side: String,
    merge: String,
}

fn origin(tag: &str) -> Origin {
    let scratch = env::temp_dir().join(format!("hh-history-{tag}-{}", Uuid::now_v7()));
    let origin = scratch.join("origin");
    fs::create_dir_all(&origin).unwrap();
    jj(&origin, &["git", "init", "--colocate"]);
    let root = commit(&origin, &["root()"], "readme.txt", "base");
    let fix = commit(&origin, &[&root], "fix.txt", "a fix");
    let side = commit(&origin, &[&root], "side.txt", "side work");
    let merge = commit(&origin, &[&fix, &side], "merge.txt", "merge side");
    jj(&origin, &["bookmark", "create", "main", "-r", &merge]);
    Origin {
        scratch,
        origin,
        root,
        fix,
        side,
        merge,
    }
}

/// A mirror cloned from `origin` the way the runner clones one.
fn mirror(origin: &Origin) -> Vcs {
    let mirror = origin.scratch.join("mirror");
    jj(
        &origin.scratch,
        &[
            "git",
            "clone",
            "--colocate",
            &origin.origin.to_string_lossy(),
            &mirror.to_string_lossy(),
        ],
    );
    Vcs::detect(&mirror).unwrap()
}

#[test]
fn the_line_is_first_parent_and_oldest_first() {
    let origin = origin("line");
    let vcs = mirror(&origin);

    let line = vcs.base_line(&origin.merge).unwrap();

    assert_eq!(line, vec![origin.root.clone(), origin.fix, origin.merge]);
    assert!(!line.contains(&origin.side));
    let _ = fs::remove_dir_all(origin.scratch);
}

#[test]
fn lightweight_and_annotated_tags_both_name_the_commit() {
    let origin = origin("tags");
    git(&origin.origin, &["tag", "v0.1.0", &origin.root]);
    git(
        &origin.origin,
        &["tag", "-a", "v0.2.0", "-m", "the second", &origin.fix],
    );
    let tree = format!("{}^{{tree}}", origin.root);
    git(&origin.origin, &["tag", "a-tree", &tree]);
    let vcs = mirror(&origin);

    let tags = vcs.tags().unwrap();

    let named: Vec<(&str, &str)> = tags
        .iter()
        .map(|tag| (tag.name.as_str(), tag.revision.as_str()))
        .collect();
    assert_eq!(
        named,
        vec![
            ("v0.1.0", origin.root.as_str()),
            ("v0.2.0", origin.fix.as_str())
        ]
    );
    for tag in &tags {
        let date = tag.tagged_at.as_deref().expect("a tag has a date");
        assert!(date.ends_with('Z'), "{date} is not in UTC");
    }
    let _ = fs::remove_dir_all(origin.scratch);
}

#[test]
fn a_tag_added_on_the_remote_appears_after_a_fetch() {
    let origin = origin("fetched-tag");
    let vcs = mirror(&origin);
    assert!(vcs.tags().unwrap().is_empty());

    git(
        &origin.origin,
        &["tag", "-a", "v1.0.0", "-m", "one", &origin.merge],
    );
    vcs.fetch().unwrap();

    let tags = vcs.tags().unwrap();
    assert_eq!(tags.len(), 1, "{tags:?}");
    assert_eq!(tags[0].name, "v1.0.0");
    assert_eq!(tags[0].revision, origin.merge);
    let _ = fs::remove_dir_all(origin.scratch);
}

#[test]
fn the_history_is_incremental_when_the_head_matches_and_whole_when_not() {
    let origin = origin("history");
    let vcs = mirror(&origin);
    let known = HistoryHead {
        revision: origin.fix.clone(),
        position: 2,
    };
    let rewritten = HistoryHead {
        revision: origin.side.clone(),
        position: 2,
    };

    let after = vcs.history(&origin.merge, Some(&known)).unwrap();
    let whole = vcs.history(&origin.merge, Some(&rewritten)).unwrap();
    let first = vcs.history(&origin.merge, None).unwrap();

    assert_eq!(after["from"], json!(3));
    assert_eq!(after["commits"], json!([origin.merge]));
    let line = json!([origin.root, origin.fix, origin.merge]);
    assert_eq!(whole["from"], json!(1));
    assert_eq!(whole["commits"], line);
    assert_eq!(first["from"], json!(1));
    assert_eq!(first["commits"], line);
    assert_eq!(first["tags"], json!([]));
    let _ = fs::remove_dir_all(origin.scratch);
}

fn line(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| name.to_string()).collect()
}

fn head(revision: &str, position: usize) -> HistoryHead {
    HistoryHead {
        revision: revision.to_string(),
        position,
    }
}

#[test]
fn a_head_at_the_end_of_the_line_leaves_nothing_to_send() {
    let (from, commits) = slice(line(&["a", "b"]), Some(&head("b", 2)));
    assert_eq!((from, commits), (3, vec![]));
}

#[test]
fn a_head_off_the_line_sends_the_whole_line() {
    let whole = line(&["a", "b", "c"]);
    for stale in [head("a", 2), head("c", 4), head("a", 0)] {
        assert_eq!(slice(whole.clone(), Some(&stale)), (1, whole.clone()));
    }
}

#[test]
fn a_spec_head_is_read_and_a_malformed_one_is_none() {
    let read = HistoryHead::from_spec(&json!({ "revision": "abc", "position": 4 }));
    assert_eq!(read, Some(head("abc", 4)));
    assert_eq!(HistoryHead::from_spec(&json!(null)), None);
    assert_eq!(HistoryHead::from_spec(&json!({ "revision": "" })), None);
    assert_eq!(
        HistoryHead::from_spec(&json!({ "revision": "abc", "position": -1 })),
        None
    );
}

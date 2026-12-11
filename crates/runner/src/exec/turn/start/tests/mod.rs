//! Where a turn starts when GitHub's copy of the task's branch moved on.
//! "GitHub" is a local repository the mirror was cloned from, as `origin`;
//! "Update branch" there is a merge of a newer `main` into the branch.

use super::*;
use std::process::Command;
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

/// A scratch directory holding an origin with `main` and the task's branch
/// one commit on top of it, and a mirror cloned from it.
struct Fixture {
    scratch: PathBuf,
    origin: PathBuf,
    mirror: PathBuf,
    /// The head Hulahoop keeps: what the branch named when it was pushed.
    head: String,
}

impl Fixture {
    fn new(tag: &str) -> Self {
        let scratch = env::temp_dir().join(format!("hh-turn-start-{tag}-{}", Uuid::now_v7()));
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
        Fixture {
            scratch,
            origin,
            mirror,
            head,
        }
    }

    /// "Update branch" on GitHub, then the fetch every turn starts with.
    /// Returns the merge commit the branch now names.
    fn update_branch(&self) -> String {
        jj(&self.origin, &["new", "main", "-m", "newer base"]);
        fs::write(self.origin.join("readme.txt"), "a widget shop, open late\n").unwrap();
        jj(&self.origin, &["bookmark", "set", "main", "-r", "@"]);
        jj(
            &self.origin,
            &["new", BRANCH, "main", "-m", "Merge main into the branch"],
        );
        jj(&self.origin, &["bookmark", "set", BRANCH, "-r", "@"]);
        let merge = commit_of(&self.origin, BRANCH);
        jj(&self.origin, &["new"]);
        jj(&self.mirror, &["git", "fetch"]);
        merge
    }

    fn vcs(&self) -> Vcs {
        Vcs::detect(&self.mirror).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.scratch);
    }
}

/// A rework's spec: it starts from the task's head, not the repository's base.
fn rework_spec(pr_branch: Value) -> Value {
    json!({
        "base_bookmark": "hulahoop/run-head",
        "repo_base_bookmark": "main",
        "pr_branch": pr_branch,
    })
}

/// Done when 1: the turn starts from the merge GitHub made, its working copy
/// sits on that merge, and its diff holds only what the turn itself changed.
#[test]
fn a_turn_after_the_branch_was_updated_starts_from_the_update() {
    let fixture = Fixture::new("updated");
    let merge = fixture.update_branch();
    let mirror = fixture.vcs();

    let start = of_turn(&mirror, &rework_spec(json!(BRANCH)), fixture.head.clone());

    assert_eq!(start.revision, merge);
    assert!(start.from_pull_request);
    let checkout = fixture.scratch.join("checkout");
    mirror.add_workspace(&checkout, &start.revision).unwrap();
    assert_eq!(commit_of(&checkout, "@-"), merge);
    fs::write(checkout.join("gadget.txt"), "a red gadget\n").unwrap();
    let vcs = Vcs::detect(&checkout).unwrap();
    assert_eq!(
        vcs.changed_paths(&checkout, &start.revision).unwrap(),
        ["gadget.txt"]
    );
}

#[test]
fn with_no_update_the_turn_starts_where_the_server_said() {
    let fixture = Fixture::new("same");
    let mirror = fixture.vcs();

    let start = of_turn(&mirror, &rework_spec(json!(BRANCH)), fixture.head.clone());

    assert_eq!(start.revision, fixture.head);
    assert!(!start.from_pull_request);
}

#[test]
fn a_task_with_no_pull_request_branch_starts_where_the_server_said() {
    let fixture = Fixture::new("no-branch");
    fixture.update_branch();
    let mirror = fixture.vcs();

    for pr_branch in [Value::Null, json!("")] {
        let start = of_turn(&mirror, &rework_spec(pr_branch), fixture.head.clone());
        assert_eq!(start.revision, fixture.head);
        assert!(!start.from_pull_request);
    }
}

/// A run started over with no parent starts from the repository's base. The
/// branch is ahead of that base whether or not anyone updated it, so the
/// turn is left where it was.
#[test]
fn a_turn_from_the_repository_s_base_ignores_the_branch() {
    let fixture = Fixture::new("from-base");
    let mirror = fixture.vcs();
    let main = commit_of(&fixture.mirror, "main@origin");
    let spec = json!({
        "base_bookmark": "main",
        "repo_base_bookmark": "main",
        "pr_branch": BRANCH,
    });

    let start = of_turn(&mirror, &spec, main.clone());

    assert_eq!(start.revision, main);
    assert!(!start.from_pull_request);
}

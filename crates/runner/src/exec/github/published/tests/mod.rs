//! A push to a pull request's branch keeps what GitHub's copy gained.
//! "GitHub" is a local repository the mirror was cloned from; the mirror's
//! git config sends `push_commit`'s github.com url there.

use super::*;
use std::process::Command;
use uuid::Uuid;

const BRANCH: &str = "hul-7-widget";
const GITHUB_URL: &str = "https://github.com/acme/widgets.git";

fn run(dir: &Path, program: &str, args: &[&str]) -> String {
    let mut command = Command::new(program);
    command.args(args).current_dir(dir);
    if program == "jj" {
        command.args(["--config", "user.name=t", "--config", "user.email=t@t"]);
    }
    let out = command.output().unwrap();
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

fn commit_of(dir: &Path, revision: &str) -> String {
    jj(
        dir,
        &["log", "--no-graph", "-r", revision, "-T", "commit_id"],
    )
}

/// A scratch directory holding an origin with `main` and the task's branch
/// one commit on top of it, and a mirror cloned from it whose pushes to
/// GitHub land in the origin.
struct Fixture {
    scratch: PathBuf,
    origin: PathBuf,
    mirror: PathBuf,
    /// The head Hulahoop keeps: what the branch named when it was pushed.
    head: String,
}

impl Fixture {
    fn new(tag: &str) -> Self {
        let scratch = env::temp_dir().join(format!("hh-push-kept-{tag}-{}", Uuid::now_v7()));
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
        let rewrite = format!("url.{}.insteadOf", origin.display());
        run(&mirror, "git", &["config", &rewrite, GITHUB_URL]);
        Fixture {
            scratch,
            origin,
            mirror,
            head,
        }
    }

    /// "Update branch" on GitHub, then the fetch every job starts with.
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

    /// What `branch` names on GitHub, asked of git so jj's view of the
    /// origin cannot hide a push.
    fn on_github(&self, branch: &str) -> Option<String> {
        let out = Command::new("git")
            .args(["rev-parse", "--verify", "--quiet"])
            .arg(format!("refs/heads/{branch}"))
            .current_dir(&self.origin)
            .output()
            .unwrap();
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    fn push<'a>(&self, head: &'a str, branch: &'a str, existing: bool) -> Push<'a> {
        Push {
            token: "test-token",
            owner: "acme",
            repo: "widgets",
            head,
            branch,
            existing,
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.scratch);
    }
}

/// Done when 2: pushing the head Hulahoop keeps, older than the branch on
/// GitHub, leaves the update where it is.
#[test]
fn a_push_of_an_older_head_leaves_the_update_in_place() {
    let fixture = Fixture::new("older");
    let merge = fixture.update_branch();

    let push = fixture.push(&fixture.head, BRANCH, true);
    let pushed = push_keeping_published(&fixture.mirror, &push).unwrap();

    assert!(!pushed);
    assert_eq!(fixture.on_github(BRANCH), Some(merge));
}

/// With no update on GitHub, a rewritten head still replaces the branch.
#[test]
fn with_no_update_a_rewritten_head_is_force_pushed() {
    let fixture = Fixture::new("rewritten");
    jj(
        &fixture.mirror,
        &["new", "main@origin", "-m", "the task's work, redone"],
    );
    fs::write(fixture.mirror.join("widget.txt"), "a green widget\n").unwrap();
    let rewritten = commit_of(&fixture.mirror, "@");
    jj(&fixture.mirror, &["new"]);

    let push = fixture.push(&rewritten, BRANCH, true);
    let pushed = push_keeping_published(&fixture.mirror, &push).unwrap();

    assert!(pushed);
    assert_eq!(fixture.on_github(BRANCH), Some(rewritten));
}

/// The first push, before the pull request exists, creates the branch.
#[test]
fn a_first_push_creates_the_branch() {
    let fixture = Fixture::new("first");
    let branch = "hul-8-gadget";
    assert_eq!(fixture.on_github(branch), None);

    let push = fixture.push(&fixture.head, branch, false);
    let pushed = push_keeping_published(&fixture.mirror, &push).unwrap();

    assert!(pushed);
    assert_eq!(fixture.on_github(branch), Some(fixture.head.clone()));
}

use super::*;
use std::{env, fs};

/// A command that outlives its limit is killed with everything it
/// started, and says so; one that finishes in time gives its output.
#[test]
fn a_command_that_hangs_is_given_up_on() {
    let started = Instant::now();
    let error = super::output_within(
        Command::new("sh").args(["-c", "sleep 30 & sleep 30"]),
        Duration::from_millis(300),
    )
    .unwrap_err();
    assert!(error.to_string().contains("gave up"), "{error}");
    assert!(started.elapsed() < Duration::from_secs(10));
    let output = super::output_within(
        Command::new("sh").args(["-c", "echo out; echo err >&2"]),
        Duration::from_secs(10),
    )
    .unwrap();
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "out\n");
    assert_eq!(String::from_utf8_lossy(&output.stderr), "err\n");
}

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
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn commit(dir: &Path, file: &str, text: &str, message: &str) {
    fs::write(dir.join(file), text).unwrap();
    jj(dir, &["commit", "-m", message]);
}

/// The task's work lands on the newest base as one change; the old head and
/// its bookmark stay where they were, and a conflict is reported, not fatal.
#[test]
fn a_rework_starts_on_the_newest_base() {
    let root = env::temp_dir().join(format!("hh-carry-{}", uuid::Uuid::now_v7()));
    fs::create_dir_all(&root).unwrap();
    jj(&root, &["git", "init"]);
    commit(&root, "a.txt", "one\n", "base");
    jj(&root, &["bookmark", "create", "main", "-r", "@-"]);
    // The task's head: changes a.txt and adds b.txt.
    // Its bookmark is not called "head": on a case-insensitive disk (macOS)
    // git confuses `refs/heads/head` with HEAD when jj adds a worktree.
    commit(&root, "a.txt", "task\n", "task a");
    commit(&root, "b.txt", "b\n", "task b");
    jj(&root, &["bookmark", "create", "task", "-r", "@-"]);
    // main moves on and touches a.txt too.
    jj(&root, &["new", "main"]);
    commit(&root, "c.txt", "c\n", "main c");
    commit(&root, "a.txt", "main\n", "main a");
    jj(&root, &["bookmark", "set", "main", "-r", "@-"]);
    let head_before = Vcs::detect(&root).unwrap().resolve("task").unwrap();

    let checkout = root.join("ws");
    let vcs = Vcs::detect(&root).unwrap();
    vcs.add_workspace(&checkout, "task").unwrap();
    let ws = Vcs::detect(&checkout).unwrap();
    let newest = ws.newest_base("main").unwrap();
    let carried = ws
        .carry_onto(&checkout, "task", &newest)
        .unwrap()
        .expect("the head is behind main");

    assert_eq!(carried.conflicts, vec!["a.txt".to_string()]);
    assert!(checkout.join("b.txt").exists() && checkout.join("c.txt").exists());
    // Nothing the agent did yet: the turn's diff is empty.
    assert!(ws
        .changed_paths(&checkout, &carried.diff_base)
        .unwrap()
        .is_empty());
    // The working copy sits directly on the newest main.
    let parent = jj(
        &checkout,
        &["log", "-r", "@-", "--no-graph", "-T", "commit_id"],
    );
    assert_eq!(parent.trim(), newest);
    assert_eq!(vcs.resolve("task").unwrap(), head_before);

    vcs.abandon(carried.merge.as_deref().unwrap()).unwrap();
    // Already current: nothing to carry.
    assert!(ws
        .carry_onto(&checkout, &newest, &newest)
        .unwrap()
        .is_none());
    // A bookmarked commit never goes, whatever asks for it.
    let _ = vcs.abandon(&newest);
    assert_eq!(vcs.resolve("main").unwrap(), newest);
    let _ = fs::remove_dir_all(&root);
}

fn parent_of_working_copy(checkout: &Path) -> String {
    jj(
        checkout,
        &["log", "-r", "@-", "--no-graph", "-T", "commit_id"],
    )
    .trim()
    .to_string()
}

/// A task's second turn reuses its checkout: what the project built there
/// survives, the turn starts on its own start revision, and what a crashed
/// turn left uncommitted stays in that turn's commit.
#[test]
fn a_second_turn_reuses_the_checkout_and_keeps_the_build() {
    let root = env::temp_dir().join(format!("hh-reuse-{}", uuid::Uuid::now_v7()));
    fs::create_dir_all(&root).unwrap();
    jj(&root, &["git", "init"]);
    commit(&root, ".gitignore", "target/\n", "ignore builds");
    commit(&root, "a.txt", "one\n", "base");
    jj(&root, &["bookmark", "create", "main", "-r", "@-"]);
    let vcs = Vcs::detect(&root).unwrap();
    let checkout = root.join("checkouts").join("task");

    vcs.add_workspace(&checkout, "main").unwrap();
    assert_eq!(
        parent_of_working_copy(&checkout),
        vcs.resolve("main").unwrap()
    );
    fs::create_dir_all(checkout.join("target")).unwrap();
    fs::write(checkout.join("target/build.out"), "warm").unwrap();
    // A turn that crashed halfway through an edit.
    fs::write(checkout.join("a.txt"), "half done\n").unwrap();

    // The next turn starts somewhere else: a head the task published.
    jj(&root, &["new", "main"]);
    commit(&root, "b.txt", "b\n", "task work");
    jj(&root, &["bookmark", "create", "next", "-r", "@-"]);
    let next = vcs.resolve("next").unwrap();

    vcs.add_workspace(&checkout, "next").unwrap();
    assert_eq!(
        fs::read_to_string(checkout.join("target/build.out")).unwrap(),
        "warm"
    );
    assert_eq!(parent_of_working_copy(&checkout), next);
    assert!(checkout.join("b.txt").exists());
    assert_eq!(fs::read_to_string(checkout.join("a.txt")).unwrap(), "one\n");
    let listed = jj(&root, &["workspace", "list"]);
    assert!(listed.contains("issue-task"), "{listed}");

    // A turn that changed nothing abandons its empty working copy from the
    // repository root; the stale checkout comes back on the next turn.
    let empty = vcs.working_copy_revision(&checkout).unwrap();
    vcs.abandon(&empty).unwrap();
    vcs.add_workspace(&checkout, "main").unwrap();
    assert_eq!(
        parent_of_working_copy(&checkout),
        vcs.resolve("main").unwrap()
    );
    assert!(checkout.join("target/build.out").exists());
    assert!(!checkout.join("b.txt").exists());

    vcs.remove_workspace(&checkout).unwrap();
    assert!(!checkout.exists());
    let listed = jj(&root, &["workspace", "list"]);
    assert!(!listed.contains("issue-task"), "{listed}");
    let _ = fs::remove_dir_all(&root);
}

/// A file the old start revision ignored, left on disk by a build, sits
/// where the new start revision tracks one. jj skips writing it, and the
/// stale copy must not become the new turn's work.
#[test]
fn a_stale_ignored_file_does_not_leak_into_the_next_turn() {
    let root = env::temp_dir().join(format!("hh-stale-{}", uuid::Uuid::now_v7()));
    fs::create_dir_all(&root).unwrap();
    jj(&root, &["git", "init"]);
    commit(&root, ".gitignore", "gen.txt\n", "ignore generated");
    jj(&root, &["bookmark", "create", "main", "-r", "@-"]);
    let vcs = Vcs::detect(&root).unwrap();
    let checkout = root.join("checkouts").join("task");

    vcs.add_workspace(&checkout, "main").unwrap();
    fs::write(checkout.join("gen.txt"), "stale\n").unwrap();
    // Snapshot: the ignored file stays out of the turn's commit.
    jj(&checkout, &["status"]);

    // The base moves on and starts tracking the generated file.
    jj(&root, &["new", "main"]);
    commit(&root, ".gitignore", "\n", "track generated");
    commit(&root, "gen.txt", "fresh\n", "generated");
    jj(&root, &["bookmark", "set", "main", "-r", "@-"]);
    let main = vcs.resolve("main").unwrap();

    vcs.add_workspace(&checkout, "main").unwrap();
    assert_eq!(parent_of_working_copy(&checkout), main);
    let diff = jj(&checkout, &["diff", "-r", "@", "--summary"]);
    assert!(diff.trim().is_empty(), "the new turn starts dirty: {diff}");
    assert_eq!(
        fs::read_to_string(checkout.join("gen.txt")).unwrap(),
        "fresh\n"
    );
    let _ = fs::remove_dir_all(&root);
}

/// A start revision the mirror does not have falls back to the next name
/// that it does.
#[test]
fn a_missing_start_falls_back_to_the_next_candidate() {
    let root = env::temp_dir().join(format!("hh-start-{}", uuid::Uuid::now_v7()));
    fs::create_dir_all(&root).unwrap();
    jj(&root, &["git", "init"]);
    commit(&root, "a.txt", "one\n", "base");
    jj(&root, &["bookmark", "create", "main", "-r", "@-"]);
    let vcs = Vcs::detect(&root).unwrap();
    let main = vcs.resolve("main").unwrap();
    let candidates = [
        "0123456789abcdef0123456789abcdef01234567".to_string(),
        "issue/x/head/1@origin".to_string(),
        String::new(),
        "main".to_string(),
    ];
    assert_eq!(vcs.resolve_first(&candidates).unwrap(), main);
    let error = vcs.resolve_first(&candidates[..2]).unwrap_err();
    assert!(
        error.to_string().contains("nothing to start from"),
        "{error}"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_conflicted_path_keeps_its_spaces() {
    assert_eq!(
        conflict_path("a b.txt    2-sided conflict").as_deref(),
        Some("a b.txt")
    );
    assert_eq!(
        conflict_path("src/v2.rs    3-sided conflict including 1 deletion").as_deref(),
        Some("src/v2.rs")
    );
    assert_eq!(conflict_path("   "), None);
}

/// A mirror with one commit on `main`, and where its reference copy goes.
fn reference_fixture(tag: &str) -> (PathBuf, Vcs, PathBuf) {
    let root = env::temp_dir().join(format!("hh-{tag}-{}", uuid::Uuid::now_v7()));
    let mirror = root.join("mirror");
    fs::create_dir_all(&mirror).unwrap();
    jj(&mirror, &["git", "init"]);
    commit(&mirror, "a.txt", "one\n", "base");
    jj(&mirror, &["bookmark", "create", "main", "-r", "@-"]);
    let vcs = Vcs::detect(&mirror).unwrap();
    let dir = root
        .join("reference")
        .join(uuid::Uuid::now_v7().to_string());
    (root, vcs, dir)
}

/// Moves `main` on by one commit that adds `file`, from the mirror root.
fn advance_main(vcs: &Vcs, file: &str, text: &str) -> String {
    let mirror = vcs.root.clone();
    jj(&mirror, &["new", "main"]);
    commit(&mirror, file, text, "base moves on");
    jj(&mirror, &["bookmark", "set", "main", "-r", "@-"]);
    vcs.resolve("main").unwrap()
}

/// One reference copy per repository: the first refresh creates it on the
/// base, and a later one moves that same directory to the newer base in
/// place, so a sandbox bind of it never goes stale.
#[test]
fn a_reference_copy_is_made_on_the_base_and_refreshed_in_place() {
    let (root, vcs, dir) = reference_fixture("ref-refresh");
    let main = vcs.resolve("main").unwrap();
    vcs.refresh_reference(&dir, &main).unwrap();
    assert_eq!(fs::read_to_string(dir.join("a.txt")).unwrap(), "one\n");
    assert_eq!(parent_of_working_copy(&dir), main);
    let listed = jj(&vcs.root, &["workspace", "list"]);
    assert!(listed.contains("reference"), "{listed}");
    #[cfg(unix)]
    let inode = {
        use std::os::unix::fs::MetadataExt;
        fs::metadata(&dir).unwrap().ino()
    };

    let newer = advance_main(&vcs, "b.txt", "two\n");
    vcs.refresh_reference(&dir, &newer).unwrap();
    assert_eq!(fs::read_to_string(dir.join("b.txt")).unwrap(), "two\n");
    assert_eq!(parent_of_working_copy(&dir), newer);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(
            fs::metadata(&dir).unwrap().ino(),
            inode,
            "the reference copy was recreated rather than updated in place"
        );
    }
    // Refreshing to the same base again is a no-op that still succeeds.
    vcs.refresh_reference(&dir, &newer).unwrap();
    assert_eq!(parent_of_working_copy(&dir), newer);
    let _ = fs::remove_dir_all(&root);
}

/// A reference copy never holds work: a file written into it is gone after
/// the next refresh, and no commit in the mirror keeps it.
#[test]
fn a_stray_file_in_a_reference_copy_is_dropped_by_the_next_refresh() {
    let (root, vcs, dir) = reference_fixture("ref-stray");
    let main = vcs.resolve("main").unwrap();
    vcs.refresh_reference(&dir, &main).unwrap();
    fs::write(dir.join("stray.txt"), "not yours\n").unwrap();
    fs::write(dir.join("a.txt"), "edited\n").unwrap();

    let newer = advance_main(&vcs, "b.txt", "two\n");
    vcs.refresh_reference(&dir, &newer).unwrap();
    let diff = jj(&dir, &["diff", "-r", "@", "--summary"]);
    assert!(
        diff.trim().is_empty(),
        "the reference copy is dirty: {diff}"
    );
    assert!(!dir.join("stray.txt").exists());
    assert_eq!(fs::read_to_string(dir.join("a.txt")).unwrap(), "one\n");
    let heads = jj(
        &vcs.root,
        &[
            "log",
            "-r",
            "heads(all())",
            "--no-graph",
            "-T",
            "commit_id ++ \"\\n\"",
            "--summary",
        ],
    );
    assert!(
        !heads.contains("stray.txt"),
        "a commit still carries the stray file: {heads}"
    );
    let _ = fs::remove_dir_all(&root);
}

/// A project down to one repository drops the reference copy and its
/// workspace.
#[test]
fn removing_a_reference_copy_deletes_it_and_its_workspace() {
    let (root, vcs, dir) = reference_fixture("ref-remove");
    let main = vcs.resolve("main").unwrap();
    vcs.refresh_reference(&dir, &main).unwrap();
    assert!(dir.exists());

    vcs.remove_reference(&dir).unwrap();
    assert!(!dir.exists());
    let listed = jj(&vcs.root, &["workspace", "list"]);
    assert!(!listed.contains("reference"), "{listed}");
    // Removing what is already gone is fine.
    vcs.remove_reference(&dir).unwrap();
    let _ = fs::remove_dir_all(&root);
}

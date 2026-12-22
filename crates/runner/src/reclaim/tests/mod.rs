use super::*;
use std::env;
use std::fs;
use std::fs::File;
use std::time::Duration;

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let root = env::temp_dir().join(format!("hh-reclaim-{name}-{}", uuid::Uuid::now_v7()));
        fs::create_dir_all(&root).unwrap();
        Scratch(fs::canonicalize(&root).unwrap())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(dir: &Path, program: &str, args: &[&str]) {
    let output = Command::new(program)
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .env("JJ_USER", "Test")
        .env("JJ_EMAIL", "test@example.com")
        .output()
        .unwrap_or_else(|error| panic!("{program} did not start: {error}"));
    assert!(
        output.status.success(),
        "{program} {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn write(root: &Path, relative: &str, contents: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

/// A repository with a Rust crate, a Node app and a Python package, each
/// ignoring what it builds the way its ecosystem does.
fn polyglot(root: &Path) {
    run(root, "git", &["init", "-q", "-b", "main"]);
    write(root, ".gitignore", "/target/\n.env\n.env.*\n.tox/\n");
    write(root, "Cargo.toml", "[package]\nname = \"a\"\n");
    write(root, "src/main.rs", "fn main() {}\n");
    write(root, "web/.gitignore", "node_modules/\ndist/\n");
    write(root, "web/package.json", "{}\n");
    write(root, "web/src/index.ts", "export {};\n");
    write(
        root,
        "py/.gitignore",
        ".venv/\n__pycache__/\n*.egg-info/\n.pytest_cache/\n",
    );
    write(root, "py/app/__init__.py", "");
    run(root, "git", &["add", "-A"]);
    run(root, "git", &["commit", "-q", "-m", "base"]);
}

/// What building each of them leaves behind, plus things that are ignored
/// and must stay.
fn build(root: &Path) {
    write(root, "target/debug/a", &"x".repeat(4096));
    write(root, "target/debug/incremental/b", &"x".repeat(1024));
    write(
        root,
        "web/node_modules/left-pad/index.js",
        &"x".repeat(2048),
    );
    write(root, "web/dist/bundle.js", "x");
    write(root, "py/.venv/bin/python", "x");
    write(root, "py/app/__pycache__/__init__.cpython-312.pyc", "x");
    write(root, "py/a.egg-info/PKG-INFO", "x");
    write(root, ".tox/py312", "x");
    // Ignored, and not rebuildable.
    write(root, ".env", "SECRET=1\n");
    write(root, ".env.local/keys", "SECRET=2\n");
    write(root, ".hulahoop/skills/run-contract.md", "contract\n");
}

fn sorted(mut paths: Vec<String>) -> Vec<String> {
    paths.sort();
    paths
}

#[test]
fn build_outputs_of_any_language_are_found_from_the_ignore_rules() {
    let scratch = Scratch::new("polyglot");
    let root = &scratch.0;
    polyglot(root);
    build(root);

    assert_eq!(
        sorted(reclaimable(root)),
        vec![
            ".tox",
            "py/.venv",
            "py/a.egg-info",
            "py/app/__pycache__",
            "target",
            "web/dist",
            "web/node_modules",
        ]
    );
}

#[test]
fn reclaiming_leaves_code_secrets_and_uncommitted_work_alone() {
    let scratch = Scratch::new("keep");
    let root = &scratch.0;
    polyglot(root);
    build(root);
    // Work nobody has committed: an edit to a tracked file and a new file.
    write(root, "src/main.rs", "fn main() { println!(\"wip\"); }\n");
    write(root, "src/new.rs", "pub fn added() {}\n");

    let reclaimed = reclaim(root);

    assert_eq!(reclaimed.paths.len(), 7);
    assert!(reclaimed.freed >= 4096 + 1024 + 2048);
    for gone in ["target", "web/node_modules", "py/.venv", ".tox"] {
        assert!(!root.join(gone).exists(), "{gone} was removed");
    }
    for kept in [
        "src/main.rs",
        "src/new.rs",
        "web/src/index.ts",
        "py/app/__init__.py",
        ".env",
        ".env.local/keys",
        ".hulahoop/skills/run-contract.md",
        ".git/HEAD",
    ] {
        assert!(root.join(kept).exists(), "{kept} is still there");
    }
    assert_eq!(
        fs::read_to_string(root.join("src/main.rs")).unwrap(),
        "fn main() { println!(\"wip\"); }\n"
    );
    // A second pass finds nothing left to take.
    assert_eq!(reclaim(root).paths, Vec::new());
}

/// A task's checkout is a jj workspace of the mirror. Its `.jj` is ignored
/// but must never be taken. Depending on the jj version the workspace has
/// a git worktree of its own or none; both are read.
#[test]
fn a_jj_workspace_is_read_with_or_without_a_git_worktree() {
    for worktree in [true, false] {
        a_jj_workspace_gives_up_its_build_outputs(worktree);
    }
}

fn a_jj_workspace_gives_up_its_build_outputs(worktree: bool) {
    let scratch = Scratch::new("jj");
    let mirror = scratch.0.join("mirror");
    fs::create_dir_all(&mirror).unwrap();
    polyglot(&mirror);
    run(&mirror, "jj", &["git", "init", "--colocate"]);
    let checkout = scratch.0.join("checkouts/p/task");
    fs::create_dir_all(checkout.parent().unwrap()).unwrap();
    run(
        &mirror,
        "jj",
        &[
            "workspace",
            "add",
            "--name",
            "task",
            "-r",
            "main",
            checkout.to_str().unwrap(),
        ],
    );
    if !worktree {
        // What an older jj leaves: no `.git` here, only the pointer in
        // `.jj/repo` to the repository the workspace belongs to.
        let _ = fs::remove_file(checkout.join(".git"));
        assert!(git_dir(&checkout).is_some(), "found through .jj/repo");
    }
    build(&checkout);

    let reclaimed = reclaim(&checkout);

    let mut gone: Vec<&str> = reclaimed
        .paths
        .iter()
        .map(|(path, _)| path.as_str())
        .collect();
    gone.sort_unstable();
    assert_eq!(
        gone,
        vec![
            ".tox",
            "py/.venv",
            "py/a.egg-info",
            "py/app/__pycache__",
            "target",
            "web/dist",
            "web/node_modules",
        ]
    );
    assert!(checkout.join(".jj/working_copy").exists());
    assert!(checkout.join("src/main.rs").exists());
    assert!(checkout.join(".env").exists());
}

/// The runner ignores its own folder through the mirror's private
/// exclude list, not the repository's `.gitignore`: the folder is still
/// kept, and what the repository itself ignores is still taken.
#[test]
fn a_folder_ignored_only_through_info_exclude_is_kept() {
    let scratch = Scratch::new("exclude");
    let mirror = scratch.0.join("mirror");
    fs::create_dir_all(&mirror).unwrap();
    run(&mirror, "git", &["init", "-q", "-b", "main"]);
    write(&mirror, ".gitignore", "/target/\n");
    write(&mirror, "src/main.rs", "fn main() {}\n");
    run(&mirror, "git", &["add", "-A"]);
    run(&mirror, "git", &["commit", "-q", "-m", "base"]);
    run(&mirror, "jj", &["git", "init", "--colocate"]);
    write(&mirror, ".git/info/exclude", "/.hulahoop/\n");
    let checkout = scratch.0.join("checkouts/p/task");
    fs::create_dir_all(checkout.parent().unwrap()).unwrap();
    let at = checkout.to_str().unwrap();
    run(
        &mirror,
        "jj",
        &["workspace", "add", "--name", "task", "-r", "main", at],
    );
    write(&checkout, "target/debug/a", "x");
    write(&checkout, ".hulahoop/memory/n.md", "a note\n");

    assert_eq!(reclaimable(&checkout), vec!["target"]);
    reclaim(&checkout);
    assert!(checkout.join(".hulahoop/memory/n.md").exists());
}

#[test]
fn checkouts_are_listed_longest_idle_first() {
    let scratch = Scratch::new("idle");
    let data = &scratch.0;
    for (task, age_secs) in [("new", 10_u64), ("old", 10_000), ("middle", 1_000)] {
        let checkout = data.join("checkouts/project").join(task);
        write(&checkout, "file", "x");
        let at = SystemTime::now() - Duration::from_secs(age_secs);
        for path in [checkout.join("file"), checkout.clone()] {
            File::open(&path).unwrap().set_modified(at).unwrap();
        }
    }
    let order: Vec<String> = checkouts(data)
        .into_iter()
        .map(|(path, _)| path.file_name().unwrap().to_string_lossy().to_string())
        .collect();
    assert_eq!(order, vec!["old", "middle", "new"]);
}

#[test]
fn what_a_killed_runner_left_behind_is_swept() {
    let scratch = Scratch::new("sweep");
    let data = &scratch.0;
    write(data, "home/lumi/job-1/.pi/agent/auth.json", "{}");
    write(data, "home/lumi/job-2/cache/blob", "x");
    write(data, "scratch/run-1/notes.md", "x");
    // Shared between runs, and not this function's to remove.
    write(data, "home/pi/.npm/cache", "x");
    write(data, "checkouts/p/t/src/main.rs", "x");

    assert_eq!(sweep_orphans(data), 3);

    assert!(!data.join("home/lumi/job-1").exists());
    assert!(!data.join("scratch/run-1").exists());
    assert!(data.join("home/pi/.npm/cache").exists());
    assert!(data.join("checkouts/p/t/src/main.rs").exists());
}

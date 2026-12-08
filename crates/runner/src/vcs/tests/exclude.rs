//! The runner keeps its own files out of every commit through the mirror's
//! private exclude list, whatever the repository's `.gitignore` says.

use crate::vcs::Vcs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

const OWN: &str = "/.hulahoop/";

fn run(dir: &Path, program: &str, args: &[&str]) -> String {
    let out = Command::new(program)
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
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn scratch(tag: &str) -> PathBuf {
    let dir = env::temp_dir().join(format!("hh-exclude-{tag}-{}", uuid::Uuid::now_v7()));
    fs::create_dir_all(&dir).unwrap();
    fs::canonicalize(&dir).unwrap()
}

fn write(root: &Path, relative: &str, contents: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

/// A mirror made the way the runner makes one, `git` then
/// `jj git init --colocate`, whose one commit on `main` holds `files`.
fn colocated(root: &Path, files: &[(&str, &str)]) -> PathBuf {
    let mirror = root.join("mirror");
    fs::create_dir_all(&mirror).unwrap();
    run(&mirror, "git", &["init", "-q", "-b", "main"]);
    write(&mirror, "a.txt", "one\n");
    for (name, text) in files {
        write(&mirror, name, text);
    }
    run(&mirror, "git", &["add", "-A"]);
    run(&mirror, "git", &["commit", "-qm", "base"]);
    run(&mirror, "jj", &["git", "init", "--colocate"]);
    mirror
}

/// A mirror whose git store lives inside `.jj`, not beside it.
fn not_colocated(root: &Path) -> PathBuf {
    let mirror = root.join("mirror");
    fs::create_dir_all(&mirror).unwrap();
    run(&mirror, "jj", &["git", "init", "--no-colocate"]);
    write(&mirror, "a.txt", "one\n");
    run(&mirror, "jj", &["commit", "-m", "base"]);
    run(&mirror, "jj", &["bookmark", "create", "main", "-r", "@-"]);
    mirror
}

/// What a turn writes: one real change and the runner's own folder.
fn a_turn_writes(checkout: &Path) {
    write(checkout, "a.txt", "changed\n");
    write(checkout, ".hulahoop/memory/n.md", "a note\n");
    write(checkout, ".hulahoop/skills/s/SKILL.md", "a skill\n");
}

fn exclude_file(mirror: &Path) -> PathBuf {
    let git_dir = run(mirror, "jj", &["git", "root"]);
    PathBuf::from(git_dir).join("info").join("exclude")
}

fn only_the_real_change(mirror: &Path) {
    let vcs = Vcs::detect(mirror).unwrap();
    vcs.exclude(&[OWN]).unwrap();
    let checkout = mirror.parent().unwrap().join("checkouts/p/task");
    vcs.add_workspace(&checkout, "main").unwrap();
    a_turn_writes(&checkout);

    assert_eq!(vcs.changed_paths(&checkout, "main").unwrap(), ["a.txt"]);
    assert!(!checkout.join(".gitignore").exists(), "no .gitignore made");
    assert!(!mirror.join(".gitignore").exists(), "no .gitignore made");
}

/// Done when 1 and 2: a colocated mirror with no `.gitignore` commits the
/// real change only, and no `.gitignore` appears.
#[test]
fn a_colocated_mirror_without_a_gitignore_keeps_the_folder_out() {
    let root = scratch("colocated");
    only_the_real_change(&colocated(&root, &[]));
    let _ = fs::remove_dir_all(root);
}

/// The git store of a mirror that is not colocated is found too.
#[test]
fn a_mirror_that_is_not_colocated_keeps_the_folder_out() {
    let root = scratch("store");
    let mirror = not_colocated(&root);
    only_the_real_change(&mirror);
    assert!(
        exclude_file(&mirror).starts_with(mirror.join(".jj")),
        "the exclusion went into the store inside .jj"
    );
    let _ = fs::remove_dir_all(root);
}

/// Writing twice adds one line, and a person's own lines are kept.
#[test]
fn excluding_twice_adds_one_line_and_keeps_what_was_there() {
    let root = scratch("twice");
    let mirror = colocated(&root, &[]);
    let file = exclude_file(&mirror);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "# mine\n*.swp").unwrap();
    let vcs = Vcs::detect(&mirror).unwrap();

    vcs.exclude(&[OWN]).unwrap();
    vcs.exclude(&[OWN]).unwrap();

    let text = fs::read_to_string(&file).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines, ["# mine", "*.swp", OWN], "{text:?}");
    let _ = fs::remove_dir_all(root);
}

/// Done when 2: a repository that already ignores the folder is unaffected,
/// and its `.gitignore` is byte for byte the same.
#[test]
fn a_repository_that_already_ignores_the_folder_is_unaffected() {
    let root = scratch("ignored");
    let gitignore = ".hulahoop\ntarget/\n";
    let mirror = colocated(&root, &[(".gitignore", gitignore)]);
    let vcs = Vcs::detect(&mirror).unwrap();
    vcs.exclude(&[OWN]).unwrap();
    let checkout = root.join("checkouts/p/task");
    vcs.add_workspace(&checkout, "main").unwrap();
    a_turn_writes(&checkout);

    assert_eq!(vcs.changed_paths(&checkout, "main").unwrap(), ["a.txt"]);
    assert_eq!(
        fs::read_to_string(checkout.join(".gitignore")).unwrap(),
        gitignore
    );
    let _ = fs::remove_dir_all(root);
}

/// Done when 4: a checkout made before the exclusion, whose working copy
/// already took the folder in, is clean on its next turn.
#[test]
fn an_old_checkout_is_clean_on_its_next_turn() {
    let root = scratch("old");
    let mirror = colocated(&root, &[]);
    let vcs = Vcs::detect(&mirror).unwrap();
    let checkout = root.join("checkouts/p/task");
    vcs.add_workspace(&checkout, "main").unwrap();
    a_turn_writes(&checkout);
    assert!(
        vcs.changed_paths(&checkout, "main")
            .unwrap()
            .iter()
            .any(|path| path.starts_with(".hulahoop/")),
        "without the exclusion the folder leaks, which is the bug"
    );

    vcs.exclude(&[OWN]).unwrap();
    vcs.add_workspace(&checkout, "main").unwrap();
    a_turn_writes(&checkout);

    assert_eq!(vcs.changed_paths(&checkout, "main").unwrap(), ["a.txt"]);
    let _ = fs::remove_dir_all(root);
}

/// A repository that tracks files under the folder: they are listed, and
/// after the restore the commit leaves them exactly as they were.
#[test]
fn tracked_files_under_the_folder_are_listed_and_restored() {
    let root = scratch("tracked");
    let tracked = ".hulahoop/skills/x/SKILL.md";
    let mirror = colocated(&root, &[(tracked, "committed\n")]);
    let vcs = Vcs::detect(&mirror).unwrap();
    vcs.exclude(&[OWN]).unwrap();
    let checkout = root.join("checkouts/p/task");
    vcs.add_workspace(&checkout, "main").unwrap();

    assert_eq!(
        vcs.tracked_under(&checkout, ".hulahoop").unwrap(),
        [tracked]
    );

    fs::remove_dir_all(checkout.join(".hulahoop")).unwrap();
    a_turn_writes(&checkout);
    vcs.restore_paths(&checkout, ".hulahoop").unwrap();

    assert_eq!(vcs.changed_paths(&checkout, "main").unwrap(), ["a.txt"]);
    assert_eq!(
        fs::read_to_string(checkout.join(tracked)).unwrap(),
        "committed\n"
    );
    assert!(
        checkout.join(".hulahoop/memory/n.md").exists(),
        "the runner's own untracked files stay on disk"
    );
    let _ = fs::remove_dir_all(root);
}

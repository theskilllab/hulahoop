//! Done when 1: the runner names no environment and no task runner outside
//! the two environment implementations.
//!
//! Every `.rs` file under `crates/runner/src` is read, except the
//! environment module itself, test directories and `*_tests.rs` files:
//! their fixtures have to build a repository of each kind.

use std::fs;
use std::path::{Path, PathBuf};

/// Every source file the guard reads, relative to `src`.
fn scanned(src: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut pending = vec![src.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(&dir).expect("read a source directory") {
            let path = entry.expect("a directory entry").path();
            let relative = path.strip_prefix(src).unwrap().to_path_buf();
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            if path.is_dir() {
                if name != "tests" && relative != Path::new("environment") {
                    pending.push(path);
                }
            } else if name.ends_with(".rs")
                && !name.ends_with("_tests.rs")
                && relative != Path::new("environment.rs")
            {
                files.push(relative);
            }
        }
    }
    files.sort();
    files
}

/// Whether `line` holds `word` on its own, in any case: not as part of a
/// longer name such as `adjust` or `justify`.
fn has_word(line: &str, word: &str) -> bool {
    let lower = line.to_lowercase();
    let is_name = |c: char| c.is_alphanumeric() || c == '_';
    lower.match_indices(word).any(|(at, _)| {
        let before = lower[..at].chars().next_back();
        let after = lower[at + word.len()..].chars().next();
        !before.is_some_and(is_name) && !after.is_some_and(is_name)
    })
}

/// What `line` names that only an environment may: `direnv`, `flake.nix`
/// or the word `just`.
fn named(line: &str) -> Option<&'static str> {
    if line.to_lowercase().contains("direnv") {
        Some("direnv")
    } else if line.contains("flake.nix") {
        Some("flake.nix")
    } else if has_word(line, "just") {
        Some("just")
    } else {
        None
    }
}

#[test]
fn the_guard_finds_the_names_and_not_longer_words() {
    assert_eq!(named("Command::new(\"direnv\")"), Some("direnv"));
    assert_eq!(
        named("let data_home = confine.direnv_data_home();"),
        Some("direnv")
    );
    assert_eq!(named("// a flake.nix is there"), Some("flake.nix"));
    assert_eq!(named("&[\"just\", \"setup\"]"), Some("just"));
    assert_eq!(named("// Just in case"), Some("just"));
    assert_eq!(named("// adjust the justification"), None);
    assert_eq!(named("let justified = 1;"), None);
}

#[test]
fn the_runner_names_no_environment_outside_the_environment_module() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let files = scanned(&src);
    assert!(
        files.iter().any(|file| file == Path::new("exec/turn.rs")),
        "the guard reads the runner's sources: {files:?}"
    );
    let mut found = Vec::new();
    for file in &files {
        let text = fs::read_to_string(src.join(file)).expect("read a source file");
        for (number, line) in text.lines().enumerate() {
            if let Some(name) = named(line) {
                found.push(format!(
                    "src/{}:{}: `{name}` in: {}",
                    file.display(),
                    number + 1,
                    line.trim()
                ));
            }
        }
    }
    assert!(
        found.is_empty(),
        "only src/environment.rs and src/environment/ may name direnv, flake.nix or just; \
         {} lines elsewhere do:\n{}",
        found.len(),
        found.join("\n")
    );
}

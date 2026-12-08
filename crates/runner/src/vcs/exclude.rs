//! The runner's own files, kept out of every commit.
//!
//! The runner writes its working files into each checkout. A repository's
//! `.gitignore` is the repository's to change, so the runner lists them in the
//! private exclude file of the git repository behind the mirror instead: jj
//! and git both read it, it is never committed, and every checkout of the
//! mirror shares it.

use super::Vcs;
use anyhow::{Context, Result};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

impl Vcs {
    /// Adds each of `patterns` to the mirror's private exclude file, once.
    /// Lines already in the file are kept, and nothing is written when every
    /// pattern is there.
    pub fn exclude(&self, patterns: &[&str]) -> Result<()> {
        let file = self.exclude_file()?;
        let existing = match fs::read_to_string(&file) {
            Ok(text) => text,
            Err(error) if error.kind() == ErrorKind::NotFound => String::new(),
            Err(error) => {
                return Err(error).with_context(|| format!("reading {}", file.display()));
            }
        };
        let Some(text) = with_patterns(&existing, patterns) else {
            return Ok(());
        };
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        fs::write(&file, text).with_context(|| format!("writing {}", file.display()))
    }

    /// The files under `path` that the checkout's working-copy commit tracks.
    pub fn tracked_under(&self, checkout: &Path, path: &str) -> Result<Vec<String>> {
        let output = self.run(checkout, "jj", &["file", "list", "-r", "@", "--", path])?;
        Ok(output
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect())
    }

    /// Puts the tracked files under `path` back to their content in the
    /// working copy's parent. Untracked files there stay on disk.
    pub fn restore_paths(&self, checkout: &Path, path: &str) -> Result<()> {
        self.run(checkout, "jj", &["restore", "--", path])?;
        Ok(())
    }

    /// `info/exclude` of the git repository jj stores the mirror in, which sits
    /// beside the mirror when it is colocated and inside `.jj` when not.
    fn exclude_file(&self) -> Result<PathBuf> {
        let git_dir = self.run(&self.root, "jj", &["git", "root"])?;
        Ok(self.root.join(git_dir.trim()).join("info").join("exclude"))
    }
}

/// `existing` with each missing pattern appended on its own line, or `None`
/// when nothing is missing.
fn with_patterns(existing: &str, patterns: &[&str]) -> Option<String> {
    let missing: Vec<&str> = patterns
        .iter()
        .copied()
        .filter(|pattern| !existing.lines().any(|line| line.trim() == *pattern))
        .collect();
    if missing.is_empty() {
        return None;
    }
    let mut text = existing.to_string();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    for pattern in missing {
        text.push_str(pattern);
        text.push('\n');
    }
    Some(text)
}

//! Getting disk back without knowing what language a project is written in.
//!
//! A task's checkout is kept between turns so a rework starts warm, and what
//! makes it warm is also what fills the disk: one Rust `target/` was 7 GB. Every
//! ecosystem already tells its version control to ignore what it builds, so a
//! *reclaimable* path is a directory the repository ignores: `target/`,
//! `node_modules/`, `.venv/`, `_build/`, whatever the project uses. Removing one
//! costs a rebuild on the task's next turn and nothing else.
//!
//! Code, version-control state and uncommitted work are never touched: an
//! ignored directory is by definition none of those, and the few ignored things
//! that are not rebuildable are on the keep list.

use crate::resources;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

/// Ignored directories that are not build output: version-control state, and
/// the skills and notes the runner writes into a checkout.
const KEEP: &[&str] = &[".jj", ".git", ".hulahoop"];

/// What was removed from one checkout.
#[derive(Debug, Default, PartialEq)]
pub struct Reclaimed {
    pub checkout: PathBuf,
    /// Each directory removed, relative to the checkout, with its size.
    pub paths: Vec<(String, u64)>,
    pub freed: u64,
}

/// The git directory behind a checkout: its own `.git` for a git worktree, or
/// the one its jj repository is backed by. A jj workspace has no `.git` of its
/// own; `.jj/repo` names the repository it belongs to, and that repository's
/// store names its git directory.
fn git_dir(checkout: &Path) -> Option<PathBuf> {
    if checkout.join(".git").exists() {
        return None; // plain `git -C` finds it
    }
    let pointer = checkout.join(".jj/repo");
    let repo = if pointer.is_file() {
        let named = fs::read_to_string(&pointer).ok()?;
        checkout.join(".jj").join(named.trim())
    } else {
        pointer
    };
    let store = repo.join("store");
    let target = fs::read_to_string(store.join("git_target")).ok()?;
    fs::canonicalize(store.join(target.trim())).ok()
}

/// A path is kept when any part of it is version-control state, the runner's
/// own folder, or looks like local secrets (`.env`, `.env.local`, `.envs/`).
fn kept(relative: &str) -> bool {
    relative
        .split('/')
        .any(|part| KEEP.contains(&part) || (part.starts_with(".env") && part != ".envrc"))
}

/// The directories in `checkout` that its repository ignores and that may be
/// removed, relative to the checkout and without a trailing slash.
///
/// Git is asked rather than `.gitignore` being parsed here: that honours nested
/// ignore files, `!` negations and `info/exclude`, and it answers with whole
/// folders (`target`) instead of the million files inside. Ignored single files
/// (a `.env`, an editor's swap file) are left alone: they are small, and some
/// of them are not rebuildable.
pub fn reclaimable(checkout: &Path) -> Vec<String> {
    let mut command = Command::new("git");
    match git_dir(checkout) {
        Some(git_dir) => {
            command.arg("--git-dir").arg(git_dir);
            command.arg("--work-tree").arg(checkout);
        }
        None => {
            command.arg("-C").arg(checkout);
        }
    }
    let output = command
        .args([
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
            "-z",
        ])
        .current_dir(checkout)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&output.stdout)
        .split('\0')
        // A directory is listed with a trailing slash; a file is not.
        .filter_map(|entry| entry.strip_suffix('/'))
        .filter(|relative| !relative.is_empty() && !relative.split('/').any(|part| part == ".."))
        .filter(|relative| !kept(relative))
        .map(str::to_string)
        .collect()
}

/// Removes every reclaimable directory from `checkout` and says what went.
pub fn reclaim(checkout: &Path) -> Reclaimed {
    let mut reclaimed = Reclaimed {
        checkout: checkout.to_path_buf(),
        ..Reclaimed::default()
    };
    for relative in reclaimable(checkout) {
        let path = checkout.join(&relative);
        // A real directory inside the checkout, never a link out of it.
        let is_dir = fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_dir());
        if !is_dir {
            continue;
        }
        let size = resources::dir_size(&path);
        if fs::remove_dir_all(&path).is_ok() {
            reclaimed.freed += size;
            reclaimed.paths.push((relative, size));
        }
    }
    reclaimed
}

/// Every task checkout under the data directory with when it was last worked
/// in, longest idle first.
pub fn checkouts(data_dir: &Path) -> Vec<(PathBuf, SystemTime)> {
    let mut found = Vec::new();
    let Ok(projects) = fs::read_dir(data_dir.join("checkouts")) else {
        return found;
    };
    for project in projects.flatten() {
        let Ok(tasks) = fs::read_dir(project.path()) else {
            continue;
        };
        for task in tasks.flatten() {
            let path = task.path();
            if fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_dir()) {
                let active = last_activity(&path);
                found.push((path, active));
            }
        }
    }
    found.sort_by_key(|(_, active)| *active);
    found
}

/// When a checkout was last worked in: the newest change among its top-level
/// entries and jj's record of the working copy, which every turn rewrites.
fn last_activity(checkout: &Path) -> SystemTime {
    let modified = |path: &Path| fs::symlink_metadata(path).and_then(|meta| meta.modified());
    let mut newest = modified(checkout).unwrap_or(SystemTime::UNIX_EPOCH);
    for dir in [checkout.to_path_buf(), checkout.join(".jj/working_copy")] {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if let Ok(at) = modified(&entry.path()) {
                newest = newest.max(at);
            }
        }
    }
    newest
}

/// Removes what a killed runner left behind and nothing live can own: the
/// private home of each Lumi question and the scratch directory of each
/// repo-less run. It runs before the runner claims anything.
pub fn sweep_orphans(data_dir: &Path) -> usize {
    let mut swept = 0;
    for left in ["home/lumi", "scratch"] {
        let Ok(entries) = fs::read_dir(data_dir.join(left)) else {
            continue;
        };
        for entry in entries.flatten() {
            if fs::remove_dir_all(entry.path()).is_ok() {
                swept += 1;
            }
        }
    }
    swept
}

#[cfg(test)]
mod tests;

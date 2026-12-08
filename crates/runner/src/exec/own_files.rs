//! The files the runner drops in a checkout for its own use, kept out of the
//! run's commit whatever the repository ignores.

use crate::environment::Environment;
use crate::vcs::Vcs;
use anyhow::{Context, Result};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

/// The runner's own folder in every checkout: skills, notes, working files.
const OWN_DIR: &str = ".hulahoop";

/// The exclude pattern for [`OWN_DIR`], anchored at the checkout's root.
const OWN_PATTERN: &str = "/.hulahoop/";

/// Keeps the runner's folder out of every checkout of `mirror`. Each turn
/// does it, so a checkout made before the runner did is covered too.
pub(super) fn exclude_own(mirror: &Vcs) -> Result<()> {
    mirror.exclude(&[OWN_PATTERN])
}

/// Keeps out what entering `env` may write into a checkout of `mirror`.
pub(super) fn exclude_entered(mirror: &Vcs, env: &dyn Environment) -> Result<()> {
    let patterns: Vec<String> = env
        .own_files()
        .iter()
        .map(|name| format!("/{name}"))
        .collect();
    let patterns: Vec<&str> = patterns.iter().map(String::as_str).collect();
    mirror.exclude(&patterns)
}

/// The files the repository itself tracks under the runner's folder. An
/// exclusion does not untrack them, so the run puts them back before its
/// commit. Not knowing them is not worth failing the turn for.
pub(super) fn tracked_own(vcs: &Vcs, checkout: &Path) -> Vec<String> {
    let tracked = vcs.tracked_under(checkout, OWN_DIR).unwrap_or_else(|error| {
        tracing::warn!(%error, "could not list the files the repository tracks under .hulahoop/");
        Vec::new()
    });
    if !tracked.is_empty() {
        tracing::warn!(count = tracked.len(), checkout = %checkout.display(), "{}", tracked_note(tracked.len()));
    }
    tracked
}

/// What the run says about a repository that tracks `count` files under the
/// runner's folder. Removing them is left to a person.
pub(super) fn tracked_note(count: usize) -> String {
    format!(
        "This repository tracks {count} file(s) under .hulahoop/. The run leaves them as they are: nothing it writes there is committed. Removing them from the repository is a person's choice."
    )
}

/// Puts the `tracked` files under the runner's folder back to their
/// committed content, so the run's commit leaves them unchanged.
///
/// The runner rewrites its folder before the agent starts, so jj may already
/// have recorded a tracked file as deleted; the copy written after that is
/// then untracked, and `jj restore` will not write over it. The copies on
/// disk go first, so the restore can always put the committed ones back.
pub(super) fn leave_tracked(vcs: &Vcs, checkout: &Path, tracked: &[String]) -> Result<()> {
    if tracked.is_empty() {
        return Ok(());
    }
    for path in tracked {
        let file = checkout.join(path);
        match fs::remove_file(&file) {
            Err(error) if error.kind() != ErrorKind::NotFound => {
                return Err(error).with_context(|| format!("removing {}", file.display()));
            }
            _ => {}
        }
    }
    vcs.restore_paths(checkout, OWN_DIR)
}

//! How a turn ended: what it left in its checkout, read once the agent has
//! finished, and how a harness that ended by itself is reported.
//!
//! The checkout reading decides whether the turn's commit is published, kept for a
//! person or abandoned. A jj error is its own answer: read as "nothing
//! changed" it would abandon the work, read as "no conflicts" it would publish
//! a head nobody can merge.

use crate::vcs::Vcs;
use anyhow::{anyhow, Error};
use hulahoop_core::StopKind;
#[cfg(unix)]
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::ExitStatus;

/// What the checkout holds once the agent has finished.
pub(super) enum Left {
    /// Nothing differs from the turn's base: the turn read and answered, so it
    /// publishes no head and its empty commit goes.
    Nothing,
    /// Changes, none in conflict: the head can be published.
    Work,
    /// Changes with these paths still in conflict. A head with conflicts
    /// cannot be pushed or merged, so the turn fails instead.
    Conflicts(Vec<String>),
    /// jj could not say; the text is its error. The turn fails and its commit
    /// stays for a person.
    Unread(String),
}

/// Reads what the turn left in `checkout` against `base`.
pub(super) fn left(vcs: &Vcs, checkout: &Path, base: &str) -> Left {
    match vcs.changed_paths(checkout, base) {
        Err(error) => return Left::Unread(format!("{error:#}")),
        Ok(paths) if paths.is_empty() => return Left::Nothing,
        Ok(_) => {}
    }
    match vcs.conflicted_paths(checkout) {
        Err(error) => Left::Unread(format!("{error:#}")),
        Ok(paths) if paths.is_empty() => Left::Work,
        Ok(paths) => Left::Conflicts(paths),
    }
}

impl Left {
    /// Whether the turn's commit must outlive it. Only an empty one goes; a
    /// commit jj could not read may hold work.
    pub(super) fn touched(&self) -> bool {
        !matches!(self, Left::Nothing)
    }

    /// Whether the head can be published.
    pub(super) fn publishable(&self) -> bool {
        matches!(self, Left::Work)
    }

    /// The run's stop kind and error, when what the turn left keeps it from
    /// publishing.
    pub(super) fn error(&self) -> Option<(StopKind, String)> {
        match self {
            Left::Conflicts(paths) => Some((
                StopKind::Conflicts,
                format!(
                    "the turn left conflicts in {}, so its work was not published",
                    paths.join(", ")
                ),
            )),
            Left::Unread(message) => Some((StopKind::RunnerError, unread(message))),
            Left::Nothing | Left::Work => None,
        }
    }
}

/// The run's error when jj could not read the checkout.
pub(super) fn unread(message: &str) -> String {
    format!(
        "jj could not read what the turn left, so its work was not published and stays in its commit: {message}"
    )
}

/// What the turn's commit says of itself once the tree is formatted.
#[derive(Default)]
pub(super) struct Told {
    /// The commit id; none when jj could not name it.
    pub(super) commit: Option<String>,
    /// The commit's author, as name and email.
    pub(super) author: (String, String),
    /// The commit's patch against the turn's base.
    pub(super) diff: String,
    /// The paths the commit changes against the turn's base.
    pub(super) paths: Vec<String>,
}

/// Reads the working-copy commit in `checkout` against `base`: its id, its
/// author, its patch and the paths it changes. Every reading is tried; the
/// second value is the first jj error, when any failed.
pub(super) fn told(vcs: &Vcs, checkout: &Path, base: &str) -> (Told, Option<String>) {
    let mut first: Option<String> = None;
    let mut note = |error: Error| {
        first.get_or_insert_with(|| format!("{error:#}"));
    };
    let commit = match vcs.working_copy_revision(checkout) {
        Ok(id) if id.is_empty() => {
            note(anyhow!("jj named no commit for the working copy"));
            None
        }
        Ok(id) => Some(id),
        Err(error) => {
            note(error);
            None
        }
    };
    let author = vcs.working_copy_author(checkout).unwrap_or_else(|error| {
        note(error);
        Default::default()
    });
    let diff = vcs.diff_from(checkout, base).unwrap_or_else(|error| {
        note(error);
        String::new()
    });
    let paths = vcs.changed_paths(checkout, base).unwrap_or_else(|error| {
        note(error);
        Vec::new()
    });
    let told = Told {
        commit,
        author,
        diff,
        paths,
    };
    (told, first)
}

/// The run's error when jj refused the head bookmark.
pub(super) fn unset(message: &str) -> String {
    format!(
        "jj could not set the turn's head bookmark, so its work was not published and stays in its commit: {message}"
    )
}

/// The kind and the sentence for a harness that ended with `status` (none
/// when it could not be read) without the runner stopping it. `tail` is the
/// last of what it printed, oldest line first.
pub(super) fn harness_ending(status: Option<ExitStatus>, tail: &[&str]) -> (StopKind, String) {
    let (kind, opening) = match (status.and_then(|s| s.code()), status.and_then(signal_of)) {
        (Some(code), _) => (
            StopKind::Quit,
            format!("the agent exited with status {code}."),
        ),
        (None, Some(signal)) => (
            StopKind::Signal,
            format!("the agent was killed by signal {signal}."),
        ),
        (None, None) => (
            StopKind::Quit,
            "the agent ended without an exit status.".to_string(),
        ),
    };
    (kind, format!("{opening}\n{}", tail.join("\n")))
}

#[cfg(unix)]
fn signal_of(status: ExitStatus) -> Option<i32> {
    status.signal()
}

#[cfg(not(unix))]
fn signal_of(_: ExitStatus) -> Option<i32> {
    None
}

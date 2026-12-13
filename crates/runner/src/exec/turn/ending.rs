//! What a turn left in its checkout, read once the agent has finished.
//!
//! The reading decides whether the turn's commit is published, kept for a
//! person or abandoned. A jj error is its own answer: read as "nothing
//! changed" it would abandon the work, read as "no conflicts" it would publish
//! a head nobody can merge.

use crate::vcs::Vcs;
use std::path::Path;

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

    /// The run's error, when what the turn left keeps it from publishing.
    pub(super) fn error(&self) -> Option<String> {
        match self {
            Left::Conflicts(paths) => Some(format!(
                "the turn left conflicts in {}, so its work was not published",
                paths.join(", ")
            )),
            Left::Unread(message) => Some(unread(message)),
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

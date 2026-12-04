//! The changes an attempt at a turn left unfinished.
//!
//! A run that fails publishes nothing, but jj kept what it changed in its
//! working-copy commit. The next attempt by the same agent starts from the
//! last published head, as every turn does, and used to redo all of it.

use super::Vcs;
use anyhow::Result;
use std::path::Path;

impl Vcs {
    /// Moves what `unfinished` changed into the checkout's working copy, so
    /// the turn carries on from it and its diff counts those changes as its
    /// own. Whether anything was brought over.
    ///
    /// Only a commit nothing has published and the working copy does not
    /// already stand on is taken. The changes are applied on top of where the
    /// working copy is, so a base that moved since is kept; what no longer
    /// fits is left as a conflict, as it is when work moves onto a new base.
    pub fn take_unfinished(&self, checkout: &Path, unfinished: &str) -> Result<bool> {
        let takeable =
            format!("({unfinished}) & mutable() & ~remote_bookmarks() & ~::@ & ~empty()");
        let found = self.run(
            checkout,
            "jj",
            &["log", "--no-graph", "-r", &takeable, "-T", "commit_id"],
        )?;
        if found.trim().is_empty() {
            return Ok(false);
        }
        self.run(
            checkout,
            "jj",
            &[
                "squash",
                "--from",
                unfinished,
                "--into",
                "@",
                "--use-destination-message",
            ],
        )?;
        Ok(!self.working_copy_diff(checkout)?.is_empty())
    }
}

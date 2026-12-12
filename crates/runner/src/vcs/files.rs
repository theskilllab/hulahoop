//! Whether a revision has any files at all.

use super::Vcs;
use anyhow::Result;

impl Vcs {
    /// Whether `revision` holds at least one file. A repository whose base is
    /// only an empty first commit has nothing to read yet.
    pub fn has_files(&self, revision: &str) -> Result<bool> {
        let listed = self.run(&self.root, "jj", &["file", "list", "-r", revision])?;
        Ok(!listed.trim().is_empty())
    }
}

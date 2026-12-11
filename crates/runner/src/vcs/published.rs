//! Whether GitHub's copy of a task's branch holds commits on top of a head.

use super::{jj_string, Vcs};

impl Vcs {
    /// The one commit `<branch>@origin` names, when `head` is a strict
    /// ancestor of it: a person added to the branch on GitHub. Nothing when
    /// there is no such remote bookmark, it names several commits, it equals
    /// `head`, it diverged or a revision is unknown.
    pub fn published_ahead(&self, branch: &str, head: &str) -> Option<String> {
        if branch.is_empty() || head.is_empty() {
            return None;
        }
        let name = jj_string(branch);
        let remote =
            self.single_commit(&format!("remote_bookmarks(exact:{name}, exact:\"origin\")"))?;
        self.is_strict_ancestor(head, &remote)
            .unwrap_or(false)
            .then_some(remote)
    }
}

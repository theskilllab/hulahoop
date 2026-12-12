//! The names a repository answers to: its short name, and `owner/name` when
//! it is on GitHub.

use super::Repo;
use crate::github;

impl Repo {
    /// `owner/name` when the repository's url is a GitHub one.
    pub fn full_name(&self) -> Option<String> {
        let (owner, name) = self.remote_url.as_deref().and_then(github::split_remote)?;
        Some(format!("{owner}/{name}"))
    }

    /// Whether `wanted` names this repository, by its short name or its full
    /// one, ignoring ASCII case: an agent may write either.
    pub fn answers_to(&self, wanted: &str) -> bool {
        let wanted = wanted.trim();
        self.name.eq_ignore_ascii_case(wanted)
            || self
                .full_name()
                .is_some_and(|full| full.eq_ignore_ascii_case(wanted))
    }
}

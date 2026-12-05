//! The cache variables a repository records: each names a folder of its own
//! in the repository's cache, which outlives the run, so what a tool fetches
//! there is not fetched again by the next run.

use super::{text, Confinement};
use std::fs;

/// Where the recorded variables point, inside the repository's cache.
const RECORDED_DIR: &str = "recorded";

impl Confinement {
    /// Points each of `names` at `<cache>/recorded/<NAME>`, made here. With no
    /// repository cache there is nowhere to point them, and nothing is set. A
    /// name that is not a plain variable name is skipped: it is also a path.
    pub fn cache_also(&mut self, names: &[String]) {
        let Some(cache) = &self.cache else {
            return;
        };
        for name in names.iter().filter(|name| plain_name(name)) {
            let dir = cache.join(RECORDED_DIR).join(name);
            if fs::create_dir_all(&dir).is_ok() {
                self.recorded_caches.push((name.clone(), dir));
            }
        }
    }

    /// Sets each recorded variable that `env` does not hold yet. It runs
    /// before the runner sets its own, so neither those nor a credential the
    /// run was given are replaced.
    pub(super) fn apply_recorded_caches(&self, env: &mut Vec<(String, String)>) {
        for (name, dir) in &self.recorded_caches {
            if !env.iter().any(|(key, _)| key == name) {
                env.push((name.clone(), text(dir)));
            }
        }
    }
}

/// Whether `name` is an upper-case variable name, safe as a folder name.
fn plain_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|first| first.is_ascii_uppercase())
        && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

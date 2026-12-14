//! What `hulahoop update` does outside itself, behind a trait so the flow
//! can be tested without a release or a terminal.

use crate::update::release::{Release, Step};
use crate::update::verify;
use anyhow::{Context, Result};
use std::fs;

/// The machine the flow works on.
pub(crate) trait Host {
    /// The latest release, its signature checked when there is a key.
    fn latest(&mut self) -> Result<Latest>;
    /// Tells the person one line.
    fn say(&mut self, line: &str);
}

/// The latest release.
#[derive(Debug, Clone)]
pub struct Latest {
    /// Its number, from `VERSION`.
    pub version: String,
    /// Whether its signature was checked against this build's key.
    pub verified: bool,
}

/// This machine: a release read through the install script, and the key
/// built into this binary.
pub struct ThisHost {
    release: Release,
    key: Option<String>,
}

impl ThisHost {
    /// A host reading `release`, checking it with `key` when there is one.
    pub fn new(release: Release, key: Option<String>) -> ThisHost {
        ThisHost { release, key }
    }
}

impl Host for ThisHost {
    fn latest(&mut self) -> Result<Latest> {
        self.release.step(Step::Check)?;
        if let Some(key) = &self.key {
            let sums = fs::read(self.release.file("SHA256SUMS")).context("reading SHA256SUMS")?;
            let signature = fs::read_to_string(self.release.file("SHA256SUMS.sig"))
                .context("reading SHA256SUMS.sig")?;
            verify::signed(&sums, &signature, key)?;
        }
        Ok(Latest {
            version: self.release.version()?,
            verified: self.key.is_some(),
        })
    }

    fn say(&mut self, line: &str) {
        println!("{line}");
    }
}

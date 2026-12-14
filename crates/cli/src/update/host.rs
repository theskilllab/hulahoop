//! What `hulahoop update` does outside itself, behind a trait so the flow
//! can be tested without a release, a server, `sudo` or a terminal.

use crate::update::release::{Release, Step};
use crate::update::server::{Server, Status};
use crate::update::service::Service;
use crate::update::{say, verify};
use anyhow::{bail, Context, Result};
use std::fs;
use std::time::Duration;
use tokio::time;

/// The machine the flow works on.
pub(crate) trait Host {
    /// The latest release, its signature checked when there is a key.
    fn latest(&mut self) -> Result<Latest>;
    /// Tells the person one line.
    fn say(&mut self, line: &str);
    /// What the live server says, changing nothing; none when none is live.
    async fn active(&mut self) -> Result<Option<Status>>;
    /// Asks the live server to hold its queue; none when none is live.
    async fn hold(&mut self) -> Result<Option<Status>>;
    /// Ends the hold on the queue.
    async fn release_hold(&mut self) -> Result<()>;
    /// Downloads this machine's asset of the release `latest` read, checks
    /// it again, and unpacks it.
    fn fetch(&mut self) -> Result<()>;
    /// Asks for `sudo` at the terminal.
    fn authorize(&mut self) -> Result<()>;
    /// Keeps `sudo`'s cache fresh while waiting.
    fn keep_authorized(&mut self);
    /// Keeps a copy of the installed version to put back.
    fn back_up(&mut self) -> Result<()>;
    /// Installs the fetched release; true when its install exited 0.
    fn swap(&mut self) -> bool;
    /// Installs the copy `back_up` kept; true when its install exited 0.
    fn put_back(&mut self) -> bool;
    /// Waits `length`.
    async fn pause(&mut self, length: Duration);
    /// The directory `back_up` writes, for a person to install by hand.
    fn previous(&self) -> String;
}

/// The latest release.
#[derive(Debug, Clone)]
pub struct Latest {
    /// Its number, from `VERSION`.
    pub version: String,
    /// Whether its signature was checked against this build's key.
    pub verified: bool,
}

/// This machine: a release read through the install script, the key built
/// into this binary, the live server and the service's files.
pub struct ThisHost {
    release: Release,
    key: Option<String>,
    server: Server,
    service: Service,
    /// The version `latest` read, which `fetch` must find again.
    read: Option<String>,
}

impl ThisHost {
    /// A host reading `release`, checking it with `key` when there is one,
    /// and updating `service` behind `server`.
    pub fn new(
        release: Release,
        key: Option<String>,
        server: Server,
        service: Service,
    ) -> ThisHost {
        ThisHost {
            release,
            key,
            server,
            service,
            read: None,
        }
    }

    /// Checks the downloaded `SHA256SUMS` against its signature, when there
    /// is a key.
    fn check_signature(&self) -> Result<()> {
        let Some(key) = &self.key else {
            return Ok(());
        };
        let sums = fs::read(self.release.file("SHA256SUMS")).context("reading SHA256SUMS")?;
        let signature = fs::read_to_string(self.release.file("SHA256SUMS.sig"))
            .context("reading SHA256SUMS.sig")?;
        verify::signed(&sums, &signature, key)
    }
}

impl Host for ThisHost {
    fn latest(&mut self) -> Result<Latest> {
        self.release.step(Step::Check)?;
        self.check_signature()?;
        let version = self.release.version()?;
        self.read = Some(version.clone());
        Ok(Latest {
            version,
            verified: self.key.is_some(),
        })
    }

    fn say(&mut self, line: &str) {
        println!("{line}");
    }

    async fn active(&mut self) -> Result<Option<Status>> {
        self.server.status().await
    }

    async fn hold(&mut self) -> Result<Option<Status>> {
        self.server.hold().await
    }

    async fn release_hold(&mut self) -> Result<()> {
        self.server.release().await
    }

    fn fetch(&mut self) -> Result<()> {
        self.release.step(Step::Fetch)?;
        self.check_signature()?;
        if Some(self.release.version()?) != self.read {
            bail!(say::RELEASE_CHANGED);
        }
        self.release.step(Step::Unpack)
    }

    fn authorize(&mut self) -> Result<()> {
        self.service.authorize()
    }

    fn keep_authorized(&mut self) {
        self.service.keep_authorized();
    }

    fn back_up(&mut self) -> Result<()> {
        self.service.back_up()
    }

    fn swap(&mut self) -> bool {
        self.service.swap(&self.release.unpacked())
    }

    fn put_back(&mut self) -> bool {
        self.service.put_back()
    }

    async fn pause(&mut self, length: Duration) {
        time::sleep(length).await;
    }

    fn previous(&self) -> String {
        self.service.previous().display().to_string()
    }
}

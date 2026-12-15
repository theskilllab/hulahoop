//! The answers of `hulahoop update` through a fake host: what it says, and
//! whether it read the latest release at all.

use crate::update::host::{Host, Latest};
use crate::update::kind::Facts;
use crate::update::server::Status;
use crate::update::{flow, Flags};
use anyhow::{anyhow, Result};
use std::path::PathBuf;
use std::time::Duration;

const READS_ONLY: &str = "the reading flow never installs";

/// A host whose latest release is given, counting the reads and keeping
/// every line said.
struct Fake {
    latest: Option<String>,
    verified: bool,
    reads: usize,
    said: Vec<String>,
}

impl Fake {
    fn with(latest: &str, verified: bool) -> Fake {
        Fake {
            latest: Some(latest.to_string()),
            verified,
            reads: 0,
            said: Vec::new(),
        }
    }

    /// A host whose release cannot be read.
    fn failing() -> Fake {
        Fake {
            latest: None,
            verified: false,
            reads: 0,
            said: Vec::new(),
        }
    }
}

impl Host for Fake {
    fn latest(&mut self) -> Result<Latest> {
        self.reads += 1;
        match &self.latest {
            Some(version) => Ok(Latest {
                version: version.clone(),
                verified: self.verified,
            }),
            None => Err(anyhow!("could not download SHA256SUMS")),
        }
    }

    fn say(&mut self, line: &str) {
        self.said.push(line.to_string());
    }

    async fn active(&mut self) -> Result<Option<Status>> {
        Ok(None)
    }

    async fn hold(&mut self) -> Result<Option<Status>> {
        unreachable!("{READS_ONLY}")
    }

    async fn release_hold(&mut self) -> Result<()> {
        unreachable!("{READS_ONLY}")
    }

    fn ready(&mut self) -> Result<()> {
        unreachable!("{READS_ONLY}")
    }

    fn fetch(&mut self) -> Result<()> {
        unreachable!("{READS_ONLY}")
    }

    fn authorize(&mut self) -> Result<()> {
        unreachable!("{READS_ONLY}")
    }

    fn keep_authorized(&mut self) {
        unreachable!("{READS_ONLY}")
    }

    fn back_up(&mut self) -> Result<()> {
        unreachable!("{READS_ONLY}")
    }

    fn swap(&mut self) -> bool {
        unreachable!("{READS_ONLY}")
    }

    fn put_back(&mut self) -> bool {
        unreachable!("{READS_ONLY}")
    }

    fn restarting(&self) -> bool {
        unreachable!("{READS_ONLY}")
    }

    async fn pause(&mut self, _length: Duration) {
        unreachable!("{READS_ONLY}")
    }

    fn previous(&self) -> String {
        unreachable!("{READS_ONLY}")
    }
}

fn facts(exe: &str, version: Option<&str>) -> Facts {
    Facts {
        exe: PathBuf::from(exe),
        linux: true,
        version: version.map(str::to_string),
    }
}

fn nix() -> Facts {
    facts("/nix/store/0abc-hulahoop/bin/.hulahoop-wrapped", None)
}

fn app() -> Facts {
    Facts {
        exe: PathBuf::from("/Applications/Hulahoop.app/Contents/MacOS/hulahoop"),
        linux: false,
        version: Some("0.4.0".to_string()),
    }
}

fn flags(check: bool) -> Flags {
    Flags { check, wait: false }
}

const NIX_BUILT: &str = "Hulahoop here was built by nix from source, so it has no release number.";
const NIX_LATEST: &str = "latest release: 0.5.0 (not verified: this build has no update key)";
const NIX_HOW: &str = "To update, update the flake input and rebuild: nix flake update hulahoop";

#[tokio::test]
async fn a_nix_install_says_how_to_update_and_check_succeeds() {
    let mut host = Fake::with("0.5.0", false);
    flow(&mut host, &nix(), false, flags(true))
        .await
        .expect("--check on nix succeeds");
    assert_eq!(host.said, [NIX_BUILT, NIX_LATEST, NIX_HOW]);
    assert_eq!(host.reads, 1, "the latest is read once");
}

#[tokio::test]
async fn a_nix_install_refuses_the_update_after_saying_the_same() {
    let mut host = Fake::with("0.5.0", false);
    let error = flow(&mut host, &nix(), false, flags(false))
        .await
        .expect_err("update on nix is refused");
    assert!(
        format!("{error:#}").contains("hulahoop update replaces nothing that nix built"),
        "{error:#}"
    );
    assert_eq!(host.said, [NIX_BUILT, NIX_LATEST, NIX_HOW]);
    assert_eq!(host.reads, 1);
}

/// Reading the latest is best effort on nix: its failure is a line, not the end.
#[tokio::test]
async fn a_nix_install_whose_latest_cannot_be_read_still_says_the_rest() {
    let mut host = Fake::failing();
    flow(&mut host, &nix(), false, flags(true))
        .await
        .expect("--check on nix succeeds without the latest");
    assert_eq!(
        host.said,
        [
            NIX_BUILT,
            "latest release: could not be read (could not download SHA256SUMS)",
            NIX_HOW,
        ]
    );
    assert_eq!(host.reads, 1);
}

#[tokio::test]
async fn the_app_is_refused_without_reading_the_latest() {
    for check in [true, false] {
        let mut host = Fake::with("0.5.0", true);
        let error = flow(&mut host, &app(), true, flags(check))
            .await
            .expect_err("the app's server is refused");
        assert!(
            format!("{error:#}")
                .contains("this is the server inside the Hulahoop app; the app updates it"),
            "check {check}: {error:#}"
        );
        assert_eq!(host.reads, 0, "check {check}: nothing read");
        assert!(host.said.is_empty(), "check {check}: {:?}", host.said);
    }
}

#[tokio::test]
async fn a_development_build_is_refused_the_update_without_reading_the_latest() {
    let mut host = Fake::with("0.5.0", true);
    let error = flow(
        &mut host,
        &facts("/home/me/target/debug/hulahoop", None),
        true,
        flags(false),
    )
    .await
    .expect_err("refused");
    assert!(
        format!("{error:#}").contains("this is a development build with no release number"),
        "{error:#}"
    );
    assert_eq!(host.reads, 0);
}

#[tokio::test]
async fn a_build_without_a_key_is_refused_the_update_without_reading_the_latest() {
    let mut host = Fake::with("0.5.0", false);
    let error = flow(
        &mut host,
        &facts("/tmp/release/hulahoop", Some("0.4.0")),
        false,
        flags(false),
    )
    .await
    .expect_err("refused");
    assert!(
        format!("{error:#}")
            .contains("this build has no update key, so it cannot verify a release"),
        "{error:#}"
    );
    assert_eq!(host.reads, 0);
}

#[tokio::test]
async fn check_says_the_installed_the_latest_and_that_it_is_available() {
    let mut host = Fake::with("0.5.0", true);
    flow(
        &mut host,
        &facts("/tmp/release/hulahoop", Some("0.4.0")),
        true,
        flags(true),
    )
    .await
    .expect("--check succeeds");
    assert_eq!(
        host.said,
        [
            "installed: 0.4.0",
            "latest:    0.5.0",
            "Hulahoop 0.5.0 is available. Run hulahoop update to install it.",
        ]
    );
    assert_eq!(host.reads, 1);
}

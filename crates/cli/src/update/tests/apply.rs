//! The installing half of `hulahoop update` through a fake host: when it
//! waits, when it holds the queue, when it swaps, and how it puts the old
//! version back.

use crate::update::host::{Host, Latest};
use crate::update::kind::Facts;
use crate::update::server::{Active, Status};
use crate::update::{flow, Flags};
use anyhow::{anyhow, Result};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Duration;

pub(super) const OLD: &str = "0.4.0";
pub(super) const NEW: &str = "0.5.0";
const PREVIOUS: &str = "/data/install/previous";

const NOTHING_INSTALLED: &str =
    "Nothing was installed. Run hulahoop update --wait to update when it ends.";
const RUN_LINE: &str = "HUL-12 \"Fix the login\" is running (Developer).";
const WAITING: &str = "Waiting for HUL-12 \"Fix the login\" to end.";
const CHECKSUM: &str =
    "the checksum of hulahoop-x86_64-unknown-linux-gnu.tar.gz does not match SHA256SUMS";

fn run() -> Active {
    Active::Run {
        task: "HUL-12".to_string(),
        title: "Fix the login".to_string(),
        agent: "Developer".to_string(),
    }
}

fn job(task: Option<&str>) -> Active {
    Active::Job {
        job: "fetch".to_string(),
        task: task.map(str::to_string),
    }
}

/// A host with a live server running 0.4.0, a release 0.5.0, and a log of
/// every call in order.
pub(super) struct Fake {
    /// What the service runs: `swap` sets the new version, `put_back` the old.
    pub(super) installed: String,
    /// Whether a server answers before the swap.
    pub(super) live: bool,
    /// What `active` reports before the swap.
    pub(super) busy: Vec<Active>,
    /// The answers `hold` gives before it holds: each refuses with these entries.
    pub(super) refusals: VecDeque<Vec<Active>>,
    pub(super) fetch_error: Option<String>,
    pub(super) back_up_error: Option<String>,
    /// What `swap` returns: whether `hulahoop install` exited 0.
    pub(super) swap_ok: bool,
    /// Whether the new server answers after the swap.
    pub(super) new_answers: bool,
    pub(super) put_back_ok: bool,
    pub(super) holding: bool,
    pub(super) ever_held: bool,
    pub(super) swapped: bool,
    pub(super) calls: Vec<&'static str>,
    pub(super) said: Vec<String>,
    /// Whether the hold stood at each `pause` before the swap.
    pub(super) holding_at_pauses: Vec<bool>,
    pub(super) pauses: Vec<Duration>,
    /// `active` calls after the swap.
    pub(super) confirms: usize,
    pub(super) ready_error: Option<String>,
    /// Whether the old version answers once it is put back.
    pub(super) old_answers: bool,
    /// What `restarting` says after `swap`, and after `put_back`.
    pub(super) restarts: bool,
    pub(super) restarts_after_put_back: bool,
    pub(super) restarting: bool,
}

impl Fake {
    pub(super) fn new() -> Fake {
        Fake {
            installed: OLD.to_string(),
            live: true,
            busy: Vec::new(),
            refusals: VecDeque::new(),
            fetch_error: None,
            back_up_error: None,
            swap_ok: true,
            new_answers: true,
            put_back_ok: true,
            holding: false,
            ever_held: false,
            swapped: false,
            calls: Vec::new(),
            said: Vec::new(),
            holding_at_pauses: Vec::new(),
            pauses: Vec::new(),
            confirms: 0,
            ready_error: None,
            old_answers: true,
            restarts: true,
            restarts_after_put_back: true,
            restarting: false,
        }
    }

    fn status(&self, active: Vec<Active>) -> Status {
        Status {
            version: Some(self.installed.clone()),
            held: self.holding,
            active,
        }
    }

    pub(super) fn count(&self, call: &str) -> usize {
        self.calls.iter().filter(|c| **c == call).count()
    }

    pub(super) fn position(&self, call: &str) -> Option<usize> {
        self.calls.iter().position(|c| *c == call)
    }

    fn positions(&self, call: &str) -> Vec<usize> {
        let at = self.calls.iter().enumerate();
        at.filter(|(_, c)| **c == call).map(|(i, _)| i).collect()
    }
}

impl Host for Fake {
    fn latest(&mut self) -> Result<Latest> {
        self.calls.push("latest");
        Ok(Latest {
            version: NEW.to_string(),
            verified: true,
        })
    }

    fn say(&mut self, line: &str) {
        self.said.push(line.to_string());
    }

    async fn active(&mut self) -> Result<Option<Status>> {
        self.calls.push("active");
        if self.swapped {
            self.confirms += 1;
            let answers = if self.installed == NEW {
                self.new_answers
            } else {
                self.old_answers
            };
            if !answers {
                return Err(anyhow!("connection refused"));
            }
            return Ok(Some(self.status(Vec::new())));
        }
        if !self.live {
            return Ok(None);
        }
        Ok(Some(self.status(self.busy.clone())))
    }

    async fn hold(&mut self) -> Result<Option<Status>> {
        self.calls.push("hold");
        if !self.live {
            return Ok(None);
        }
        if let Some(entries) = self.refusals.pop_front() {
            return Ok(Some(self.status(entries)));
        }
        self.holding = true;
        self.ever_held = true;
        Ok(Some(self.status(Vec::new())))
    }

    async fn release_hold(&mut self) -> Result<()> {
        self.calls.push("release_hold");
        self.holding = false;
        Ok(())
    }

    fn ready(&mut self) -> Result<()> {
        self.calls.push("ready");
        match &self.ready_error {
            Some(error) => Err(anyhow!(error.clone())),
            None => Ok(()),
        }
    }

    fn fetch(&mut self) -> Result<()> {
        self.calls.push("fetch");
        match &self.fetch_error {
            Some(error) => Err(anyhow!(error.clone())),
            None => Ok(()),
        }
    }

    fn authorize(&mut self) -> Result<()> {
        self.calls.push("authorize");
        Ok(())
    }

    fn keep_authorized(&mut self) {
        self.calls.push("keep_authorized");
    }

    fn back_up(&mut self) -> Result<()> {
        self.calls.push("back_up");
        match &self.back_up_error {
            Some(error) => Err(anyhow!(error.clone())),
            None => Ok(()),
        }
    }

    fn swap(&mut self) -> bool {
        self.calls.push("swap");
        self.swapped = true;
        self.installed = NEW.to_string();
        self.restarting = self.restarts;
        self.swap_ok
    }

    fn put_back(&mut self) -> bool {
        self.calls.push("put_back");
        self.installed = OLD.to_string();
        self.restarting = self.restarts_after_put_back;
        self.put_back_ok
    }

    fn restarting(&self) -> bool {
        self.restarting
    }

    async fn pause(&mut self, length: Duration) {
        self.calls.push("pause");
        if !self.swapped {
            self.holding_at_pauses.push(self.holding);
        }
        self.pauses.push(length);
    }

    fn previous(&self) -> String {
        PREVIOUS.to_string()
    }
}

/// The binary `hulahoop install` put where the service runs it.
fn service() -> Facts {
    Facts {
        exe: PathBuf::from("/usr/local/lib/hulahoop/hulahoop"),
        linux: true,
        version: Some(OLD.to_string()),
    }
}

/// A release binary anywhere else.
pub(super) fn unpacked() -> Facts {
    Facts {
        exe: PathBuf::from("/tmp/release/hulahoop"),
        linux: true,
        version: Some(OLD.to_string()),
    }
}

fn wait(wait: bool) -> Flags {
    Flags { check: false, wait }
}

pub(super) async fn update(host: &mut Fake, facts: &Facts, wait_flag: bool) -> Result<()> {
    flow(host, facts, true, wait(wait_flag)).await
}

pub(super) fn message(result: Result<()>) -> String {
    format!("{:#}", result.expect_err("the update fails"))
}

#[tokio::test]
async fn with_wait_it_waits_unheld_until_the_hold_is_given_then_swaps_once() {
    let mut host = Fake::new();
    host.busy = vec![run()];
    host.refusals = VecDeque::from([vec![run()], vec![run()]]);

    update(&mut host, &service(), true)
        .await
        .expect("the update ends well");

    let holds = host.positions("hold");
    assert_eq!(holds.len(), 3, "{:?}", host.calls);
    assert_eq!(host.count("swap"), 1, "{:?}", host.calls);
    let swap = host.position("swap").unwrap();
    assert!(
        holds[2] < swap,
        "the swap follows the third hold: {:?}",
        host.calls
    );
    assert!(
        host.holding_at_pauses.len() >= 2,
        "it paused between the refusals: {:?}",
        host.calls
    );
    assert!(
        host.holding_at_pauses.iter().all(|held| !held),
        "no hold stands while it waits: {:?}",
        host.holding_at_pauses
    );
    let kept = host.positions("keep_authorized");
    assert!(
        kept.iter().any(|at| *at > holds[0] && *at < holds[2]),
        "sudo is kept fresh while it waits: {:?}",
        host.calls
    );
    let fetch = host.position("fetch").unwrap();
    let authorize = host.position("authorize").unwrap();
    assert!(
        fetch < authorize && authorize < holds[0],
        "{:?}",
        host.calls
    );
    let back_up = host.position("back_up").unwrap();
    assert!(holds[2] < back_up && back_up < swap, "{:?}", host.calls);
    let waiting = host.said.iter().filter(|line| *line == WAITING).count();
    assert_eq!(waiting, 1, "said once for one entry: {:?}", host.said);
    assert!(
        !host
            .said
            .iter()
            .any(|line| line.contains(NOTHING_INSTALLED)),
        "{:?}",
        host.said
    );
    let installing = host
        .said
        .iter()
        .position(|l| l == "Installing Hulahoop 0.5.0.");
    assert!(installing.is_some(), "{:?}", host.said);
    assert_eq!(
        host.said.last().map(String::as_str),
        Some("Hulahoop 0.5.0 is running."),
        "{:?}",
        host.said
    );
    assert_eq!(host.count("put_back"), 0);
}

#[tokio::test]
async fn without_wait_something_active_names_it_and_fetches_nothing() {
    let mut host = Fake::new();
    host.busy = vec![run(), job(Some("HUL-7")), job(None)];

    let error = message(update(&mut host, &service(), false).await);

    assert!(error.contains(NOTHING_INSTALLED), "{error}");
    for line in [
        RUN_LINE,
        "a fetch job for HUL-7 is running.",
        "a fetch job is running.",
    ] {
        assert!(
            host.said.iter().any(|l| l == line),
            "{line}: {:?}",
            host.said
        );
    }
    for call in ["fetch", "authorize", "hold", "back_up", "swap"] {
        assert_eq!(host.count(call), 0, "no {call}: {:?}", host.calls);
    }
}

#[tokio::test]
async fn without_wait_a_refused_hold_names_the_entry_and_installs_nothing() {
    let mut host = Fake::new();
    host.refusals = VecDeque::from([vec![run()]]);

    let error = message(update(&mut host, &service(), false).await);

    assert!(error.contains(NOTHING_INSTALLED), "{error}");
    assert!(host.said.iter().any(|l| l == RUN_LINE), "{:?}", host.said);
    assert_eq!(host.count("hold"), 1, "{:?}", host.calls);
    for call in ["back_up", "swap", "put_back"] {
        assert_eq!(host.count(call), 0, "no {call}: {:?}", host.calls);
    }
}

#[tokio::test]
async fn a_failed_fetch_ends_before_sudo_and_the_hold() {
    let mut host = Fake::new();
    host.fetch_error = Some(CHECKSUM.to_string());

    let error = message(update(&mut host, &service(), false).await);

    assert!(error.contains(CHECKSUM), "{error}");
    for call in ["authorize", "hold", "back_up", "swap"] {
        assert_eq!(host.count(call), 0, "no {call}: {:?}", host.calls);
    }
}

#[tokio::test]
async fn a_new_version_that_never_answers_is_put_back_and_the_hold_released() {
    let mut host = Fake::new();
    host.new_answers = false;

    let error = message(update(&mut host, &service(), false).await);

    assert!(
        error.contains(
            "Hulahoop 0.5.0 did not answer within 60s. 0.4.0 is back in place. See journalctl -u hulahoop.service."
        ),
        "{error}"
    );
    assert_eq!(host.confirms, 60, "60 tries: {:?}", host.calls);
    assert_eq!(host.installed, OLD, "the old version is back");
    let put_back = host.position("put_back").expect("put back");
    let released = host.positions("release_hold");
    assert!(
        released.iter().any(|at| *at > put_back),
        "the hold is released after the put back: {:?}",
        host.calls
    );
}

#[tokio::test]
async fn a_failed_put_back_names_the_command_to_run() {
    let mut host = Fake::new();
    host.new_answers = false;
    host.put_back_ok = false;

    let error = message(update(&mut host, &service(), false).await);

    assert!(
        error.contains(
            "Hulahoop 0.5.0 did not answer within 60s, and putting 0.4.0 back failed: run /data/install/previous/hulahoop install. See journalctl -u hulahoop.service."
        ),
        "{error}"
    );
    assert!(host.count("release_hold") >= 1, "{:?}", host.calls);
}

#[tokio::test]
async fn a_confirmed_version_whose_install_failed_stays_with_unmet_needs() {
    let mut host = Fake::new();
    host.swap_ok = false;

    let error = message(update(&mut host, &service(), false).await);

    assert!(
        error.contains("the update is in place, with unmet needs"),
        "{error}"
    );
    assert!(
        host.said.iter().any(|l| l
            == "Hulahoop 0.5.0 is installed and running, but hulahoop install reported needs of a run that are not met; see above."),
        "{:?}",
        host.said
    );
    assert_eq!(host.count("put_back"), 0, "{:?}", host.calls);
    assert_eq!(host.installed, NEW);
}

#[tokio::test]
async fn with_no_server_there_is_no_hold_and_the_confirm_decides() {
    let mut host = Fake::new();
    host.live = false;

    update(&mut host, &service(), false)
        .await
        .expect("the new server answers");

    assert!(!host.ever_held, "{:?}", host.calls);
    assert_eq!(host.count("swap"), 1, "{:?}", host.calls);
    assert_eq!(host.count("put_back"), 0, "{:?}", host.calls);

    let mut silent = Fake::new();
    silent.live = false;
    silent.new_answers = false;

    let error = message(update(&mut silent, &service(), false).await);

    assert!(error.contains("did not answer within 60s"), "{error}");
    assert_eq!(silent.count("swap"), 1, "{:?}", silent.calls);
    assert_eq!(silent.count("put_back"), 1, "{:?}", silent.calls);
    assert_eq!(silent.installed, OLD);
}

#[tokio::test]
async fn a_failed_backup_releases_the_hold_and_swaps_nothing() {
    let mut host = Fake::new();
    host.back_up_error = Some("copying /usr/local/lib/hulahoop/hulahoop: disk full".to_string());

    let error = message(update(&mut host, &service(), false).await);

    assert!(error.contains("disk full"), "{error}");
    let back_up = host.position("back_up").unwrap();
    let released = host.positions("release_hold");
    assert!(released.iter().any(|at| *at > back_up), "{:?}", host.calls);
    assert_eq!(host.count("swap"), 0, "{:?}", host.calls);
    assert!(!host.holding, "no hold is left standing");
}

#[tokio::test]
async fn an_unpacked_binary_with_a_run_active_names_the_task() {
    let mut host = Fake::new();
    host.busy = vec![run()];

    let error = message(update(&mut host, &unpacked(), false).await);

    assert!(error.contains(NOTHING_INSTALLED), "{error}");
    assert!(host.said.iter().any(|l| l == RUN_LINE), "{:?}", host.said);
    assert_eq!(host.count("fetch"), 0, "{:?}", host.calls);
}

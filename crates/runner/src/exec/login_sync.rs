//! Keeping a live home's subscription sign-in the same as every other run's.
//!
//! A harness that refreshes a sign-in gets a new refresh token and the old
//! one stops working, for every run that holds it. So while a harness runs,
//! the runner syncs its home's sign-in with the server every few seconds: it
//! hands over what the harness wrote and puts into the home what another run
//! stored since. The sign-in with the later expiry wins on both sides.

use super::home::{read_home_file, safe_home_path, write_private_file, LOGIN_FILES};
use crate::client::Client;
use anyhow::{Context, Result};
use hulahoop_core::credential::{oauth_expires, Refresh};
use hulahoop_core::redact::Redactor;
use hulahoop_core::LOGIN_SYNC_SECS;
use serde_json::{json, Value};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;
use tokio::task::JoinHandle;
use tokio::time::{self, Instant, MissedTickBehavior};

/// The watcher of one live home. Dropping it stops the watching; [`stop`]
/// also waits for a sync under way, so nothing writes the home afterwards.
///
/// [`stop`]: LoginSync::stop
pub(super) struct LoginSync {
    state: Arc<Mutex<Watcher>>,
    task: Option<JoinHandle<()>>,
}

impl LoginSync {
    /// Starts watching `home` for `owner` (`runs/<id>` or `jobs/<id>`).
    /// `None` when the spec's credential refreshes nothing, as an API key.
    pub(super) fn spawn(
        client: Client,
        owner: String,
        spec: &Value,
        home: &Path,
        redactor: Redactor,
    ) -> Option<Self> {
        let credential = &spec["credential"];
        let refresh: Refresh = serde_json::from_value(credential.get("refresh")?.clone()).ok()?;
        if !LOGIN_FILES.contains(&refresh.file.as_str()) {
            return None;
        }
        let held = credential["files"]
            .as_array()?
            .iter()
            .find(|file| file.get(0).and_then(Value::as_str) == Some(refresh.file.as_str()))
            .and_then(|file| file.get(1)?.as_str())
            .and_then(|contents| refresh.entry_in(contents));
        let watcher = Watcher {
            client,
            owner,
            version: refresh.version,
            refresh,
            home: home.to_path_buf(),
            redactor,
            held,
            posted: None,
        };
        let state = Arc::new(Mutex::new(watcher));
        let every = Duration::from_secs(LOGIN_SYNC_SECS);
        let ticking = state.clone();
        let task = tokio::spawn(async move {
            let mut ticker = time::interval_at(Instant::now() + every, every);
            ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
            loop {
                ticker.tick().await;
                ticking.lock().await.tick().await;
            }
        });
        Some(LoginSync {
            state,
            task: Some(task),
        })
    }

    /// One sync at once, such as before a harness starts again.
    pub(super) async fn now(&self) {
        self.state.lock().await.tick().await;
    }

    /// Stops watching and waits until no sync is under way, so the home's
    /// login file can go.
    pub(super) async fn stop(mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
            let _ = task.await;
        }
    }
}

impl Drop for LoginSync {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

/// What one home's watcher knows between syncs. No field is ever logged:
/// three of them hold a sign-in.
struct Watcher {
    client: Client,
    owner: String,
    refresh: Refresh,
    home: PathBuf,
    redactor: Redactor,
    /// The entry last known to be in the home.
    held: Option<Value>,
    /// The `login_version` the home's entry is at.
    version: i64,
    /// The last entry handed over, so one the server refused is not sent on
    /// every tick.
    posted: Option<Value>,
}

impl Watcher {
    async fn tick(&mut self) {
        let handed = self.home_entry().filter(|entry| {
            Some(entry) != self.held.as_ref() && Some(entry) != self.posted.as_ref()
        });
        if let Some(entry) = &handed {
            self.redactor.learn(entry);
        }
        let body = json!({
            "connector": self.refresh.connector,
            "row": self.refresh.row,
            "version": self.version,
            "entry": handed,
        });
        let reply = match self.client.sync_credential(&self.owner, body).await {
            Ok(reply) => reply,
            Err(error) => {
                tracing::warn!(owner = %self.owner, %error, "could not sync the sign-in");
                return;
            }
        };
        if handed.is_some() {
            self.posted = handed.clone();
        }
        let Some(version) = reply["version"].as_i64() else {
            return;
        };
        if reply["stored"] == true {
            self.held = handed;
        }
        if let Some(entry) = reply.get("entry").filter(|entry| entry.is_object()) {
            self.redactor.learn(entry);
            if let Err(error) = self.take(entry) {
                tracing::warn!(owner = %self.owner, %error, "could not put the current sign-in in the home");
                return;
            }
        }
        self.version = version;
    }

    /// The sign-in the home's file holds now.
    fn home_entry(&self) -> Option<Value> {
        let contents = read_home_file(&self.home, &self.refresh.file).ok()?;
        self.refresh.entry_in(&contents)
    }

    /// Puts the server's sign-in in the home, unless the home's own expires
    /// later: then the home's is the newer one and goes to the server on the
    /// next tick.
    fn take(&mut self, entry: &Value) -> Result<()> {
        let contents = read_home_file(&self.home, &self.refresh.file)?;
        let current = self.refresh.entry_in(&contents);
        if current
            .as_ref()
            .is_some_and(|current| oauth_expires(entry) < oauth_expires(current))
        {
            return Ok(());
        }
        if current.as_ref() != Some(entry) {
            let written = self
                .refresh
                .with_entry(&contents, entry)
                .context("the login file is not the expected JSON")?;
            replace_atomically(&self.home, &self.refresh.file, &written)?;
            self.held = self.refresh.entry_in(&written);
        } else {
            self.held = current;
        }
        Ok(())
    }
}

/// Writes a login file through a private temporary file beside it and a
/// rename, so a harness reading it never sees half a sign-in.
fn replace_atomically(home: &Path, relative: &str, contents: &str) -> Result<()> {
    let path = safe_home_path(home, relative)?;
    let name = path
        .file_name()
        .context("a login file has a name")?
        .to_string_lossy();
    let temporary = path.with_file_name(format!(".{name}.hulahoop-sync"));
    match fs::remove_file(&temporary) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let written = write_private_file(&temporary, contents)
        .and_then(|()| fs::rename(&temporary, &path).map_err(Into::into));
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written
}

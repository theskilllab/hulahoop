//! The working diff of a run in progress, taken while the agent works so a
//! person can watch the change grow.
//!
//! It runs as its own task with its own interval: a slow diff or a slow server
//! never holds up the heartbeat, the output stream, or the run's limits. It
//! reads the checkout with git only, and never with jj: jj snapshots the working
//! copy on every command, which would race the agent's own jj commands. Every
//! checkout is a colocated jj workspace (a git worktree), so git sees the same
//! files; `GIT_OPTIONAL_LOCKS=0` keeps git off the index lock the agent may need.

use crate::client::{Client, LiveDiffSent};
use crate::sandbox::Confinement;
use anyhow::{bail, Context, Result};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::time::Duration;
use tokio::process::Command;
use tokio::task::JoinHandle;
use tokio::time;
use tokio::time::{Instant, MissedTickBehavior};

/// A checkout git can read, and the commit its diff is taken from.
#[derive(Debug, Clone)]
pub(crate) struct LiveDiffSource {
    checkout: PathBuf,
    base: String,
    /// The sandbox git runs in: the checkout is what the agent is writing.
    confine: Option<Confinement>,
}

impl LiveDiffSource {
    /// The source for a checkout, or `None` when git cannot read it (a checkout
    /// that is not colocated) or does not know the base commit. Called once,
    /// before the agent starts; `base` is a commit id.
    pub(crate) async fn new(
        checkout: &Path,
        base: &str,
        confine: Option<Confinement>,
    ) -> Option<Self> {
        let source = LiveDiffSource {
            checkout: checkout.to_path_buf(),
            base: base.trim().to_string(),
            confine,
        };
        if source.base.is_empty() {
            return None;
        }
        let commit = format!("{}^{{commit}}", source.base);
        let known = source
            .git(&["rev-parse", "--verify", "--quiet", &commit])
            .await
            .ok()?;
        Some(LiveDiffSource {
            base: known.trim().to_string(),
            ..source
        })
    }

    async fn git(&self, args: &[&str]) -> Result<String> {
        let (status, stdout, stderr) = self.git_raw(args).await?;
        if !status.success() {
            bail!(
                "git {} failed: {}",
                args.join(" "),
                String::from_utf8_lossy(&stderr).trim()
            );
        }
        Ok(String::from_utf8_lossy(&stdout).into_owned())
    }

    async fn git_raw(&self, args: &[&str]) -> Result<(ExitStatus, Vec<u8>, Vec<u8>)> {
        // What the agent can write in the checkout must not make git run code:
        // no fsmonitor, no hooks, no external diff.
        let mut full = vec![
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-C",
        ];
        let checkout = self.checkout.to_string_lossy().to_string();
        full.push(&checkout);
        full.extend_from_slice(args);
        let mut command = match &self.confine {
            Some(confine) => Command::from(confine.command(&self.checkout, "git", &full)?),
            None => {
                let mut command = Command::new("git");
                command.args(&full);
                command
            }
        };
        let output = command
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_TERMINAL_PROMPT", "0")
            // A timed-out tick drops this future; the git process goes with it.
            .kill_on_drop(true)
            .output()
            .await
            .with_context(|| format!("running git {}", args.join(" ")))?;
        Ok((output.status, output.stdout, output.stderr))
    }

    /// The checkout against the base: tracked changes, then every untracked,
    /// unignored file as a new file. Stops adding new files once the patch is
    /// past the byte limit, since the cap would drop them anyway.
    pub(crate) async fn take(&self) -> Result<String> {
        let mut patch = self
            .git(&[
                "diff",
                "--no-color",
                "--no-ext-diff",
                "--no-renames",
                &self.base,
            ])
            .await?;
        let untracked = self
            .git(&["ls-files", "--others", "--exclude-standard", "-z"])
            .await?;
        for path in untracked.split('\0').filter(|path| !path.is_empty()) {
            if patch.len() > hulahoop_core::LIVE_DIFF_BYTE_LIMIT {
                break;
            }
            // `--no-index` exits 1 when the files differ, which is always here.
            let (status, stdout, stderr) = self
                .git_raw(&[
                    "diff",
                    "--no-color",
                    "--no-ext-diff",
                    "--no-index",
                    "--",
                    "/dev/null",
                    path,
                ])
                .await?;
            if status.code().is_some_and(|code| code > 1) {
                tracing::debug!(path, stderr = %String::from_utf8_lossy(&stderr).trim(), "could not diff an untracked file");
                continue;
            }
            patch.push_str(&String::from_utf8_lossy(&stdout));
        }
        Ok(patch)
    }
}

/// Remembers the working diff sent last, so the same diff is not sent on every
/// tick of a run where nothing changed.
#[derive(Debug, Default)]
pub(crate) struct LiveDiffTracker {
    last: Option<u64>,
}

impl LiveDiffTracker {
    /// The diff to send, capped at a file boundary under the live byte limit,
    /// or `None` when it is the one sent last.
    pub(crate) fn changed(&mut self, patch: &str) -> Option<String> {
        let capped = hulahoop_core::cap_patch(patch, hulahoop_core::LIVE_DIFF_BYTE_LIMIT);
        let mut hasher = DefaultHasher::new();
        capped.hash(&mut hasher);
        let hash = hasher.finish();
        if self.last == Some(hash) {
            return None;
        }
        self.last = Some(hash);
        Some(capped)
    }

    /// Forgets the last diff, after a send that failed.
    pub(crate) fn forget(&mut self) {
        self.last = None;
    }
}

/// The live diff task of one run. Dropping it stops the task, however the run
/// ends.
pub(crate) struct LiveDiffTask(JoinHandle<()>);

impl Drop for LiveDiffTask {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Starts taking and sending the live diff of `run_id` every `every`.
pub(crate) fn spawn(
    client: Client,
    run_id: String,
    source: LiveDiffSource,
    every: Duration,
    limit: Duration,
) -> LiveDiffTask {
    LiveDiffTask(tokio::spawn(async move {
        let mut ticker = time::interval_at(Instant::now() + every, every);
        // A tick that ran long is followed by a full interval, never a burst.
        ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut tracker = LiveDiffTracker::default();
        loop {
            ticker.tick().await;
            tick(&client, &run_id, &source, &mut tracker, limit).await;
        }
    }))
}

/// One live diff: taken, and sent when it changed. Any failure is only logged:
/// the live diff is a view, and the run goes on.
async fn tick(
    client: &Client,
    run_id: &str,
    source: &LiveDiffSource,
    tracker: &mut LiveDiffTracker,
    limit: Duration,
) {
    let patch = match time::timeout(limit, source.take()).await {
        Ok(Ok(patch)) => patch,
        Ok(Err(error)) => {
            tracing::debug!(run_id, %error, "could not take the live diff");
            return;
        }
        Err(_) => {
            tracing::debug!(run_id, "the live diff took too long; skipping this tick");
            return;
        }
    };
    let Some(patch) = tracker.changed(&patch) else {
        return;
    };
    match time::timeout(limit, client.live_diff(run_id, &patch)).await {
        Ok(Ok(LiveDiffSent::Sent)) => {}
        // The same diff would be refused again; the next change is tried.
        Ok(Ok(LiveDiffSent::TooLarge)) => {
            tracing::debug!(
                run_id,
                bytes = patch.len(),
                "the server refused the live diff as too large"
            );
        }
        Ok(Err(error)) => {
            tracing::debug!(run_id, %error, "could not send the live diff");
            // Nothing arrived, so the next tick sends the same diff again.
            tracker.forget();
        }
        Err(_) => {
            tracing::debug!(run_id, "sending the live diff took too long");
            tracker.forget();
        }
    }
}

#[cfg(test)]
mod tests;

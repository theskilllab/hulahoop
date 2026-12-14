//! A release read through the steps of `scripts/install.sh`, in a directory
//! of its own. The script already downloads and checks a release for the
//! first install; running its steps keeps one way of reading a release, and
//! reads `file://` as well as GitHub.

use anyhow::{anyhow, bail, Context, Result};
use std::ffi::OsString;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use tempfile::TempDir;

/// The script, as built into this binary.
const SCRIPT: &str = include_str!("../../../../scripts/install.sh");

/// What the script prefixes each of its errors with when it runs a step.
const PREFIX: &str = "hulahoop update: ";

/// One step of the script, as `HULAHOOP_INSTALL_STEP` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Downloads `SHA256SUMS`, `VERSION` and `SHA256SUMS.sig`, and checks `VERSION`.
    Check,
    /// Does what `Check` does, then downloads this machine's asset and checks it.
    #[allow(dead_code, reason = "the installing half of hulahoop update uses it")]
    Fetch,
    /// Unpacks the fetched asset into `unpacked()`.
    #[allow(dead_code, reason = "the installing half of hulahoop update uses it")]
    Unpack,
}

impl Step {
    fn name(self) -> &'static str {
        match self {
            Step::Check => "check",
            Step::Fetch => "fetch",
            Step::Unpack => "unpack",
        }
    }
}

/// A release's directory, removed when the release is dropped, and what the
/// script runs with besides this process's environment.
pub struct Release {
    dir: TempDir,
    env: Vec<(OsString, OsString)>,
}

impl Release {
    /// A fresh, empty directory for a release.
    pub fn open() -> Result<Release> {
        let dir = tempfile::Builder::new()
            .prefix("hulahoop-update-")
            .tempdir()
            .context("making a directory for the release")?;
        Ok(Release {
            dir,
            env: Vec::new(),
        })
    }

    /// The same release, with `env` set for the script as well, so a test
    /// points the script at a release of its own without touching the process.
    #[cfg(test)]
    pub fn with_env(mut self, env: Vec<(OsString, OsString)>) -> Release {
        self.env = env;
        self
    }

    /// Runs one step of the script in this release's directory. The release
    /// read is always the latest, so `HULAHOOP_VERSION` is not passed on.
    pub fn step(&self, step: Step) -> Result<()> {
        let output = self.run_script(step)?;
        if output.status.success() {
            return Ok(());
        }
        let reason = reason(&String::from_utf8_lossy(&output.stderr));
        if reason.is_empty() {
            bail!(
                "the {} step of the release failed ({})",
                step.name(),
                output.status
            );
        }
        Err(anyhow!(reason))
    }

    /// The release's number, from its `VERSION`.
    pub fn version(&self) -> Result<String> {
        let text =
            fs::read_to_string(self.file("VERSION")).context("reading the release's VERSION")?;
        Ok(text.trim().to_string())
    }

    /// A file a step downloaded, by name.
    pub fn file(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// Where `Step::Unpack` puts the release.
    #[allow(dead_code, reason = "the installing half of hulahoop update uses it")]
    pub fn unpacked(&self) -> PathBuf {
        self.dir.path().join("release")
    }

    fn run_script(&self, step: Step) -> Result<Output> {
        let mut child = Command::new("bash")
            .arg("-s")
            .env_remove("HULAHOOP_VERSION")
            .envs(self.env.iter().map(|(name, value)| (name, value)))
            .env("HULAHOOP_INSTALL_STEP", step.name())
            .env("HULAHOOP_INSTALL_DIR", self.dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| match error.kind() {
                ErrorKind::NotFound => anyhow!("bash is needed to read a release"),
                _ => anyhow!(error).context("running bash"),
            })?;
        child
            .stdin
            .take()
            .context("the script's stdin")?
            .write_all(SCRIPT.as_bytes())
            .context("giving bash the script")?;
        child.wait_with_output().context("waiting for the script")
    }
}

/// The script's stderr as an error: the lines the script itself wrote,
/// without their prefix. A tool it ran (curl, tar) writes its own line before
/// the script's, which says the same in the person's terms; only when the
/// script wrote none is the whole of stderr the reason.
fn reason(stderr: &str) -> String {
    let own: Vec<&str> = stderr
        .lines()
        .filter_map(|line| line.strip_prefix(PREFIX))
        .collect();
    if own.is_empty() {
        return stderr.trim().to_string();
    }
    own.join("\n").trim().to_string()
}

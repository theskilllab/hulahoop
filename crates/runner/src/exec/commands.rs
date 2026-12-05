//! A repository's recorded setup and format commands: what the envelope says
//! about them, filling them in where the repository records nothing yet, and
//! running them in the checkout through the repository's environment.

use super::*;
use crate::environment::{Environment, Tools};
use serde_json::Map;
use std::fs;
use std::path::Component;

/// What the envelope's `repository` section says: the environment the
/// repository records, its two commands, and the files the server wants to
/// see while something is not recorded yet. All empty for a run with no
/// repository.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct Recorded {
    pub environment: Option<String>,
    pub setup: String,
    pub format: String,
    pub fill_from: Vec<String>,
    /// The tool folders and cache variables it records.
    pub tools: Tools,
}

impl Recorded {
    pub fn from_spec(spec: &Value) -> Self {
        let section = &spec["repository"];
        let text = |key: &str| section[key].as_str().unwrap_or_default().to_string();
        Recorded {
            environment: section["environment"].as_str().map(str::to_string),
            setup: text("setup_command"),
            format: text("format_command"),
            fill_from: section["fill_from"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|path| path.as_str().map(str::to_string))
                .collect(),
            tools: Tools::from_section(section),
        }
    }

    /// The program each line of the commands starts with, so the sandbox can
    /// show it wherever it lives. A path is left out: it names something in
    /// the tree, which the sandbox already shows.
    pub fn programs(&self) -> Vec<String> {
        [&self.setup, &self.format]
            .into_iter()
            .flat_map(|command| program_words(command))
            .map(str::to_string)
            .collect()
    }
}

/// The exit code of a shell that did not find a command.
const NOT_FOUND: i64 = 127;

/// The first word of each line of `command` that names a program to look up
/// on the PATH: not a comment, a path, or a variable set for the line.
fn program_words(command: &str) -> impl Iterator<Item = &str> {
    command
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .filter(|word| !word.starts_with('#') && !word.contains('/') && !word.contains('='))
}

/// Fills in what the repository records nothing of yet: sends the server the
/// environment found at `checkout` and the files it asked for, and returns
/// the commands it recorded. Nothing to fill: `recorded` as it is.
pub(super) async fn fill(
    client: &Client,
    run_id: &str,
    checkout: &Path,
    env: &dyn Environment,
    recorded: Recorded,
) -> Result<Recorded> {
    if recorded.fill_from.is_empty() {
        return Ok(recorded);
    }
    let files = read_files(checkout, &recorded.fill_from);
    let reply = client
        .record_repository(run_id, env.name(), &files)
        .await
        .context("could not record the repository's environment and commands")?;
    let text = |key: &str| reply[key].as_str().unwrap_or_default().to_string();
    Ok(Recorded {
        environment: Some(env.name().to_string()),
        setup: text("setup_command"),
        format: text("format_command"),
        fill_from: Vec::new(),
        tools: recorded.tools,
    })
}

/// The text of each of `paths` in `checkout`, by path. A path that is not
/// a readable file inside the checkout is left out.
fn read_files(checkout: &Path, paths: &[String]) -> Map<String, Value> {
    paths
        .iter()
        .filter(|path| inside_tree(path))
        .filter_map(|path| {
            let text = fs::read_to_string(checkout.join(path)).ok()?;
            Some((path.clone(), Value::String(text)))
        })
        .collect()
}

/// Whether `path` stays inside the tree it is joined to.
fn inside_tree(path: &str) -> bool {
    Path::new(path)
        .components()
        .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
}

/// Where the repository's commands run: its checkout, inside its environment
/// and the run's sandbox, with their logs in the run's artifacts.
pub(super) struct InTree<'a> {
    pub checkout: &'a Path,
    pub artifact_dir: &'a Path,
    pub watch: &'a RunWatch,
    pub confine: Option<&'a Confinement>,
    pub env: &'a dyn Environment,
}

impl InTree<'_> {
    /// Runs the setup command, the only one allowed to need the network.
    /// `None` when it succeeded or there is none, else why the run fails.
    /// It runs as `sh -e`, so a line that fails stops it; a failure inside
    /// an `a && b` or `a || b` chain does not, as in any shell.
    pub fn setup(&self, command: &str) -> Result<Option<String>> {
        if command.trim().is_empty() {
            return Ok(None);
        }
        let log = self.artifact_dir.join("setup.log");
        let outcome = self.run(command, &log)?;
        let minutes = hulahoop_core::SETUP_WALL_CLOCK_MINUTES;
        if outcome.timed_out {
            return Ok(Some(format!(
                "The repository's setup command did not finish within {minutes} minutes: `{command}`"
            )));
        }
        if outcome.exit_code == Some(0) {
            return Ok(None);
        }
        if outcome.exit_code == Some(NOT_FOUND) {
            let missing = self.missing_programs(command);
            if !missing.is_empty() {
                return Ok(Some(format!(
                    "The repository's setup command needs {}, which is not on this run's PATH. Install it on this machine, or record the folder it is in for this repository.\n{}",
                    missing.join(", "),
                    log_tail(&log, 20)
                )));
            }
        }
        let exit = outcome
            .exit_code
            .map_or_else(|| "no code".to_string(), |code| code.to_string());
        Ok(Some(format!(
            "The repository's setup command failed (exit {exit}): `{command}`. This is a problem of the repository's setup, not of the task.\n{}",
            log_tail(&log, 20)
        )))
    }

    /// The programs `command`'s lines start with that the run cannot find,
    /// each in backquotes. The shell is asked, in the same sandbox and
    /// environment, rather than its error text read.
    fn missing_programs(&self, command: &str) -> Vec<String> {
        let mut missing: Vec<String> = Vec::new();
        for word in program_words(command) {
            let quoted = format!("`{word}`");
            if !missing.contains(&quoted) && !self.finds(word) {
                missing.push(quoted);
            }
        }
        missing
    }

    /// Whether the run's shell finds `program`.
    fn finds(&self, program: &str) -> bool {
        let argv = self
            .env
            .argv(&["sh", "-c", "command -v \"$1\" >/dev/null", "sh", program]);
        let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
        run_command(self.checkout, &argv, 1, None, None, self.confine)
            .is_ok_and(|outcome| outcome.exit_code == Some(0))
    }

    /// Runs the format command on the tree the agent left. A failure leaves
    /// the tree as the agent did, and is only logged.
    pub fn format(&self, command: &str) {
        if command.trim().is_empty() || fs::create_dir_all(self.artifact_dir).is_err() {
            return;
        }
        let log = self.artifact_dir.join("format.log");
        match self.run(command, &log) {
            Ok(outcome) if outcome.exit_code == Some(0) => {}
            Ok(outcome) => tracing::warn!(
                exit_code = ?outcome.exit_code,
                timed_out = outcome.timed_out,
                "the repository's format command failed; the tree is left as the agent left it"
            ),
            Err(error) => tracing::warn!(%error, "could not run the repository's format command"),
        }
    }

    /// Runs `command` with its output in `log`, which is there afterwards
    /// even when the command printed nothing, so a person can tell it ran.
    fn run(&self, command: &str, log: &Path) -> Result<Outcome> {
        fs::write(log, "")?;
        let argv = self.env.argv(&["sh", "-e", "-c", command]);
        let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
        run_command(
            self.checkout,
            &argv,
            hulahoop_core::SETUP_WALL_CLOCK_MINUTES,
            Some(log),
            Some(self.watch),
            self.confine,
        )
    }
}

/// The last `lines` lines of the file at `path`, in order.
fn log_tail(path: &Path, lines: usize) -> String {
    let text = fs::read_to_string(path).unwrap_or_default();
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

#[cfg(test)]
mod tests;

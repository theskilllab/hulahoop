//! What the decision model is shown about a failed run: what a person would
//! read to find out why it failed, with every secret the server stores
//! redacted first.

use crate::model::Run;
use crate::run_log;
use hulahoop_core::redact::Redactor;
use hulahoop_core::RunStatus;
use std::path::Path;
use tokio::fs;

/// How many of the last lines of the run's output are shown.
const OUTPUT_LINES: usize = 40;
/// How many of the last lines of the setup log are shown.
const SETUP_LINES: usize = 60;
/// The longest a quoted line is shown, in characters.
const LINE_CHARS: usize = 400;

/// The run's reason for failing, then the end of its output, then its setup
/// log when the agent left no output, each redacted with `redactor`. A file
/// that cannot be read is left out; nothing here fails.
pub(crate) async fn evidence(run: &Run, redactor: &Redactor) -> String {
    let mut text = match run
        .error
        .as_deref()
        .filter(|error| !error.trim().is_empty())
    {
        Some(error) => redactor.redact(error),
        None if run.status == RunStatus::TimedOut.as_str() => "timed out".to_string(),
        None => "it left no reason".to_string(),
    };
    let directory = Path::new(&run.artifact_dir);
    let output = run_log::read(directory).await;
    if !output.trim().is_empty() {
        text.push_str("\n--- end of the run's output ---\n");
        text.push_str(&last_lines(&output, OUTPUT_LINES, redactor));
    } else if let Ok(setup) = fs::read_to_string(directory.join("setup.log")).await {
        text.push_str("\n--- setup log ---\n");
        text.push_str(&last_lines(&setup, SETUP_LINES, redactor));
    }
    text
}

/// The last `count` lines of `text`, redacted as one block and then each cut
/// to [`LINE_CHARS`]. Redacting before the cut keeps a secret that straddles
/// the cut from leaking its start; redacting the block whole matches a
/// multi-line secret such as a private key.
fn last_lines(text: &str, count: usize, redactor: &Redactor) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let tail = lines[lines.len().saturating_sub(count)..].join("\n");
    redactor
        .redact(&tail)
        .lines()
        .map(|line| line.chars().take(LINE_CHARS).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

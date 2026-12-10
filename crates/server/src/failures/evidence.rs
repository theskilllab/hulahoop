//! What the decision model is shown about a failed run: what a person would
//! read to find out why it failed.

use crate::model::Run;
use crate::run_log;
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
/// log when the agent left no output. A file that cannot be read is left
/// out; nothing here fails.
pub(crate) async fn evidence(run: &Run) -> String {
    let mut text = match run
        .error
        .as_deref()
        .filter(|error| !error.trim().is_empty())
    {
        Some(error) => error.to_string(),
        None if run.status == RunStatus::TimedOut.as_str() => "timed out".to_string(),
        None => "it left no reason".to_string(),
    };
    let directory = Path::new(&run.artifact_dir);
    let output = run_log::read(directory).await;
    if !output.trim().is_empty() {
        text.push_str("\n--- end of the run's output ---\n");
        text.push_str(&last_lines(&output, OUTPUT_LINES));
    } else if let Ok(setup) = fs::read_to_string(directory.join("setup.log")).await {
        text.push_str("\n--- setup log ---\n");
        text.push_str(&last_lines(&setup, SETUP_LINES));
    }
    text
}

/// The last `count` lines of `text`, each cut to [`LINE_CHARS`].
fn last_lines(text: &str, count: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(count)..]
        .iter()
        .map(|line| line.chars().take(LINE_CHARS).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

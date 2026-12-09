//! What the model is shown about a failed run: the error's first line, the
//! end of the setup log and the end of the run's output, each line redacted
//! and keyed so the model can choose one.

use hulahoop_core::redact::Redactor;
use std::collections::HashSet;

/// How many of the setup log's last lines are shown.
const SETUP_LINES: usize = 20;
/// How many of the output's last lines are shown.
const OUTPUT_LINES: usize = 15;
/// A longer line is cut, so one line cannot crowd out the rest.
const LINE_CHARS: usize = 300;

/// Where a line was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    Error,
    SetupLog,
    Output,
}

impl Place {
    /// As stored in `run_readings.quote_from`.
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Place::Error => "error",
            Place::SetupLog => "setup_log",
            Place::Output => "output",
        }
    }

    fn heading(self) -> &'static str {
        match self {
            Place::Error => "Error",
            Place::SetupLog => "Setup log (last lines)",
            Place::Output => "Output (last lines)",
        }
    }

    fn prefix(self) -> &'static str {
        match self {
            Place::Error => "e",
            Place::SetupLog => "s",
            Place::Output => "o",
        }
    }
}

/// One line the model may choose, redacted.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Line {
    /// `e`, `s01`…, `o01`…: the option's key.
    pub key: String,
    pub text: String,
    pub place: Place,
}

/// The texts a failed run left, as read from the run and its folder.
pub(super) struct Sources<'a> {
    /// `runs.error`: its first line is the reason, the rest output.
    pub error: &'a str,
    /// `setup.log`, empty when there is none.
    pub setup_log: &'a str,
    /// The run log, read only when the error has no output of its own.
    pub run_log: &'a str,
}

/// Every line the model is shown, in order.
#[derive(Debug, Default)]
pub(super) struct Material {
    lines: Vec<Line>,
}

impl Material {
    /// The candidate lines of a run, redacted before they are keyed, without
    /// blank lines or repeats.
    pub(super) fn gather(sources: &Sources, redactor: &Redactor) -> Material {
        let error_output: Vec<&str> = sources.error.lines().skip(1).collect();
        let output = if non_blank(&error_output).is_empty() {
            sources.run_log.lines().collect()
        } else {
            error_output
        };
        let sections = [
            (Place::Error, sources.error.lines().take(1).collect()),
            (
                Place::SetupLog,
                last(sources.setup_log.lines(), SETUP_LINES),
            ),
            (Place::Output, last(output.into_iter(), OUTPUT_LINES)),
        ];
        let mut seen = HashSet::new();
        let mut lines = Vec::new();
        for (place, texts) in sections {
            let mut number = 0;
            for text in texts {
                let text = cut(redactor.redact(text).trim());
                if text.is_empty() || !seen.insert(text.clone()) {
                    continue;
                }
                number += 1;
                let key = match place {
                    Place::Error => place.prefix().to_string(),
                    _ => format!("{}{number:02}", place.prefix()),
                };
                lines.push(Line { key, text, place });
            }
        }
        Material { lines }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub(super) fn lines(&self) -> &[Line] {
        &self.lines
    }

    /// The line offered under `key`, when one was.
    pub(super) fn line(&self, key: &str) -> Option<&Line> {
        self.lines.iter().find(|line| line.key == key)
    }

    /// The lines as the model reads them: each under its heading, prefixed
    /// with its key.
    pub(super) fn state(&self) -> String {
        let mut state = String::new();
        let mut heading = None;
        for line in &self.lines {
            if heading != Some(line.place) {
                if heading.is_some() {
                    state.push('\n');
                }
                state.push_str(line.place.heading());
                state.push('\n');
                heading = Some(line.place);
            }
            state.push_str(&format!("{}: {}\n", line.key, line.text));
        }
        state
    }
}

fn non_blank<'a>(lines: &[&'a str]) -> Vec<&'a str> {
    lines
        .iter()
        .copied()
        .filter(|line| !line.trim().is_empty())
        .collect()
}

/// The last `count` non-blank lines, in their order.
fn last<'a>(lines: impl Iterator<Item = &'a str>, count: usize) -> Vec<&'a str> {
    let lines = non_blank(&lines.collect::<Vec<_>>());
    lines[lines.len().saturating_sub(count)..].to_vec()
}

/// `text` cut to [`LINE_CHARS`] characters, on a character boundary. It is
/// cut after redaction, so a cut cannot leave part of a secret unmatched.
fn cut(text: &str) -> String {
    text.chars().take(LINE_CHARS).collect()
}

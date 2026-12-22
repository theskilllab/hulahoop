//! Measures and the list to problems, and their wording.

use crate::known::{Kind, Known, KNOWN_PATH};
use crate::measure::Measure;
use std::collections::BTreeSet;
use std::fmt;

/// The most lines of code a file not on the list may hold.
pub const LIMIT: usize = 500;

/// One broken rule, printed as one line.
#[derive(Debug)]
pub struct Problem {
    text: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

/// A problem with a file, kept with the place it sorts by. `line` is 0 for a
/// problem with the whole file, so it comes before the file's lines.
struct Found<'a> {
    path: &'a str,
    line: usize,
    text: String,
}

/// Every problem the measured files and the list hold: the list's own first,
/// in its line order, then the rest by path and line.
pub fn judge(measured: &[(String, Measure)], known: &Known) -> Vec<Problem> {
    let mut found = Vec::new();
    for (path, measure) in measured {
        found.extend(judge_length(
            path,
            measure,
            ceiling(known, Kind::Long, path),
        ));
        found.extend(judge_inline(
            path,
            measure,
            ceiling(known, Kind::Inline, path),
        ));
    }
    found.extend(missing(measured, known));
    found.sort_by(|a, b| (a.path, a.line).cmp(&(b.path, b.line)));
    let list = known.bad.iter().cloned();
    list.chain(found.into_iter().map(|f| f.text))
        .map(|text| Problem { text })
        .collect()
}

fn ceiling(known: &Known, kind: Kind, path: &str) -> Option<usize> {
    known
        .entries
        .iter()
        .find(|e| e.kind == kind && e.path == path)
        .map(|e| e.ceiling)
}

fn judge_length<'a>(path: &'a str, measure: &Measure, listed: Option<usize>) -> Option<Found<'a>> {
    let lines = measure.code_lines;
    let message = match listed {
        None if lines > LIMIT => format!(
            "{lines} lines of code, the limit is {LIMIT} (AGENTS.md, \"Keep files small\"). Put the new code in a new module."
        ),
        Some(_) if lines <= LIMIT => format!(
            "{lines} lines of code, within the limit now. Remove its \"long\" line from {KNOWN_PATH}."
        ),
        Some(ceiling) if lines > ceiling => format!(
            "{lines} lines of code, listed at {ceiling} in {KNOWN_PATH}. A listed file may shrink, not grow (AGENTS.md, \"Keep files small\")."
        ),
        _ => return None,
    };
    Some(whole_file(path, message))
}

fn judge_inline<'a>(path: &'a str, measure: &Measure, listed: Option<usize>) -> Vec<Found<'a>> {
    let count = measure.inline.len();
    match listed {
        None => measure
            .inline
            .iter()
            .map(|module| Found {
                path,
                line: module.line,
                text: format!(
                    "{path}:{}: tests inline in mod {} (AGENTS.md, \"Tests sit in a tests/ folder\"). Move them to a tests/ folder and leave \"#[cfg(test)] mod tests;\".",
                    module.line, module.name
                ),
            })
            .collect(),
        Some(_) if count == 0 => vec![whole_file(
            path,
            format!("no inline tests now. Remove its \"inline\" line from {KNOWN_PATH}."),
        )],
        Some(ceiling) if count > ceiling => vec![whole_file(
            path,
            format!(
                "{count} inline test modules, listed at {ceiling} in {KNOWN_PATH} (AGENTS.md, \"Tests sit in a tests/ folder\")."
            ),
        )],
        Some(_) => Vec::new(),
    }
}

/// Listed paths that are not among the measured files, each once.
fn missing<'a>(measured: &[(String, Measure)], known: &'a Known) -> Vec<Found<'a>> {
    let present: BTreeSet<&str> = measured.iter().map(|(path, _)| path.as_str()).collect();
    let absent: BTreeSet<&str> = known
        .entries
        .iter()
        .map(|e| e.path.as_str())
        .filter(|path| !present.contains(path))
        .collect();
    absent
        .into_iter()
        .map(|path| {
            whole_file(
                path,
                format!("listed in {KNOWN_PATH} and not found. Remove its line."),
            )
        })
        .collect()
}

fn whole_file(path: &str, message: String) -> Found<'_> {
    Found {
        path,
        line: 0,
        text: format!("{path}: {message}"),
    }
}

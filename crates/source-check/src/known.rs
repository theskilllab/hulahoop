//! `crates/source-check/known.txt`: the files that break a rule today.

use crate::judge::LIMIT;
use crate::measure::Measure;

/// Where the list sits, relative to the root.
pub const KNOWN_PATH: &str = "crates/source-check/known.txt";

/// Which rule an entry lets a file break.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// More than 500 lines of code.
    Long,
    /// Inline test modules.
    Inline,
}

/// One line of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The rule.
    pub kind: Kind,
    /// The most the file may hold.
    pub ceiling: usize,
    /// The file, relative to the root.
    pub path: String,
}

/// The parsed list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known {
    /// The entries, in file order.
    pub entries: Vec<Entry>,
    /// Problems with the list itself, as ready-made lines.
    pub bad: Vec<String>,
}

impl Kind {
    /// The word that starts an entry of this kind.
    pub fn word(self) -> &'static str {
        match self {
            Kind::Long => "long",
            Kind::Inline => "inline",
        }
    }
}

/// Parses the list's text.
pub fn parse(text: &str) -> Known {
    let mut known = Known {
        entries: Vec::new(),
        bad: Vec::new(),
    };
    for (at, line) in text.lines().enumerate() {
        let number = at + 1;
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some(entry) = entry(trimmed) else {
            known.bad.push(format!(
                "{KNOWN_PATH}:{number}: cannot read \"{line}\". Expected \"long <number> <path>\" or \"inline <number> <path>\"."
            ));
            continue;
        };
        if known
            .entries
            .iter()
            .any(|e| e.kind == entry.kind && e.path == entry.path)
        {
            known.bad.push(format!(
                "{KNOWN_PATH}:{number}: {} is listed twice as \"{}\".",
                entry.path,
                entry.kind.word()
            ));
            continue;
        }
        known.entries.push(entry);
    }
    known
}

fn entry(line: &str) -> Option<Entry> {
    let fields: Vec<&str> = line.split_whitespace().collect();
    let [kind, ceiling, path] = fields[..] else {
        return None;
    };
    let kind = match kind {
        "long" => Kind::Long,
        "inline" => Kind::Inline,
        _ => return None,
    };
    Some(Entry {
        kind,
        ceiling: ceiling.parse().ok()?,
        path: path.to_string(),
    })
}

/// The list for the measured files: the `--list` output.
pub fn render(measured: &[(String, Measure)]) -> String {
    let mut sorted: Vec<&(String, Measure)> = measured.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    let long = sorted
        .iter()
        .filter(|(_, m)| m.code_lines > LIMIT)
        .map(|(path, m)| format!("long {} {path}\n", m.code_lines));
    let inline = sorted
        .iter()
        .filter(|(_, m)| !m.inline.is_empty())
        .map(|(path, m)| format!("inline {} {path}\n", m.inline.len()));
    long.chain(inline).collect()
}

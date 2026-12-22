//! `crates/source-check/known.txt`: the files that break a rule today.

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

/// Parses the list's text.
pub fn parse(text: &str) -> Known {
    let _ = text;
    todo!()
}

/// The list for the measured files: the `--list` output.
pub fn render(measured: &[(String, Measure)]) -> String {
    let _ = measured;
    todo!()
}

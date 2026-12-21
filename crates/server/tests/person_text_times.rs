//! A sentence a person reads never holds a clock time: the server writes the
//! moment as a token with `moments::moment`, and the app words it in the
//! device's own zone and hour habit. This test reads the server's, the
//! runner's and the core crate's sources and fails on a string literal that
//! formats an hour (`%H`, `%I`) or names "UTC", outside a short list of files
//! that keep a zone on purpose.

use std::path::{Path, PathBuf};
use std::{env, fs, iter};

/// Files that may name a zone or format an hour, each with its reason.
const ALLOWED: &[(&str, &str)] = &[
    (
        "server/src/routines/schedule.rs",
        "routines keep the workspace's zone",
    ),
    (
        "server/src/routines/briefing.rs",
        "routines keep the workspace's zone",
    ),
    (
        "server/src/mcp/routine_tools/told.rs",
        "routines keep the workspace's zone",
    ),
    ("server/src/mcp/report_tools.rs", "cost days are UTC"),
    ("server/src/cost.rs", "cost days are UTC"),
    ("server/src/db.rs", "a backup file's name"),
    (
        "server/src/services/stored.rs",
        "parsing SQLite's own time text",
    ),
    (
        "server/src/services/runs/archive.rs",
        "parsing SQLite's own time text",
    ),
];

/// What the scan looks for inside a string literal.
const FORBIDDEN: &[&str] = &["%H", "%I", "UTC"];

/// The crates whose sources are read, under `crates/`.
const SCANNED: &[&str] = &["server/src", "runner/src", "core/src"];

fn crates() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// Every `.rs` file under `dir`, less test folders and `tests.rs` files.
fn sources(dir: &Path, found: &mut Vec<PathBuf>) {
    let entries =
        fs::read_dir(dir).unwrap_or_else(|e| panic!("cannot read {}: {e}", dir.display()));
    for entry in entries {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        if path.is_dir() {
            if name != "tests" {
                sources(&path, found);
            }
        } else if name.ends_with(".rs") && name != "tests.rs" {
            found.push(path);
        }
    }
}

/// The text of each string literal in `source` that begins before its first
/// `#[cfg(test)]`, with the line it starts on. Comments are skipped.
fn literals(source: &str) -> Vec<(usize, String)> {
    let code = source.split("#[cfg(test)]").next().unwrap_or_default();
    let chars: Vec<char> = code.chars().collect();
    let mut found = Vec::new();
    let mut line = 1;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if c == '\n' {
            line += 1;
            i += 1;
        } else if c == '/' && next == Some('/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if c == '\'' && next == Some('"') && chars.get(i + 2) == Some(&'\'') {
            i += 3;
        } else if c == 'r' && (next == Some('"') || next == Some('#')) && !ident_before(&chars, i) {
            let hashes = chars[i + 1..].iter().take_while(|&&h| h == '#').count();
            if chars.get(i + 1 + hashes) != Some(&'"') {
                i += 1;
                continue;
            }
            let close: Vec<char> = iter::once('"').chain(iter::repeat_n('#', hashes)).collect();
            let start = i + 2 + hashes;
            let mut end = start;
            while end < chars.len() && !chars[end..].starts_with(&close) {
                end += 1;
            }
            let text: String = chars[start..end.min(chars.len())].iter().collect();
            found.push((line, text.clone()));
            line += text.matches('\n').count();
            i = end + close.len();
        } else if c == '"' {
            let start = i + 1;
            let mut end = start;
            while end < chars.len() && chars[end] != '"' {
                end += if chars[end] == '\\' { 2 } else { 1 };
            }
            let text: String = chars[start..end.min(chars.len())].iter().collect();
            found.push((line, text.clone()));
            line += text.matches('\n').count();
            i = end + 1;
        } else {
            i += 1;
        }
    }
    found
}

/// Whether the `r` at `i` ends an identifier, as in `for"…` never but
/// `bar"` would: then it does not open a raw string.
fn ident_before(chars: &[char], i: usize) -> bool {
    i > 0 && (chars[i - 1].is_alphanumeric() || chars[i - 1] == '_')
}

/// Every line, as `file:line: text`, whose string literal holds a clock
/// format or names UTC, in files not on [`ALLOWED`].
fn offences() -> Vec<String> {
    let root = crates();
    let mut offences = Vec::new();
    for dir in SCANNED {
        let mut files = Vec::new();
        sources(&root.join(dir), &mut files);
        files.sort();
        for file in files {
            let relative = file
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if ALLOWED.iter().any(|(allowed, _)| *allowed == relative) {
                continue;
            }
            let source = fs::read_to_string(&file).unwrap();
            for (line, text) in literals(&source) {
                if FORBIDDEN.iter().any(|word| text.contains(word)) {
                    offences.push(format!("{relative}:{line}: \"{text}\""));
                }
            }
        }
    }
    offences
}

#[test]
fn no_sentence_holds_a_clock_time_or_names_utc() {
    let offences = offences();
    assert!(
        offences.is_empty(),
        "a sentence a person reads holds a clock time or names UTC; \
         write the moment with `moments::moment` and the app words it in the \
         device's zone:\n{}",
        offences.join("\n")
    );
}

#[test]
fn every_allowed_file_still_exists() {
    let root = crates();
    for (file, reason) in ALLOWED {
        assert!(
            root.join(file).is_file(),
            "{file} is allowed ({reason}) but is gone; drop it from the list"
        );
    }
}

#[test]
fn the_scan_finds_a_literal_and_skips_comments_and_tests() {
    let source = r##"
// "at 14:32 UTC" in a comment is fine
fn line(at: &str) -> String {
    format!("starts at {} UTC", at)
}
fn raw() -> &'static str { r#"%H:%M"# }
#[cfg(test)]
mod tests { const X: &str = "UTC"; }
"##;

    let texts: Vec<String> = literals(source).into_iter().map(|(_, t)| t).collect();

    assert_eq!(texts, ["starts at {} UTC", "%H:%M"]);
}

//! The move to SeaORM is finished: what still runs through sqlx is listed
//! here, carries a `// sqlx:` line saying why, and is named in the "What
//! stays on sqlx" section of `docs/DATABASE.md`. A change to one of the three
//! fails these tests until the other two follow.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Every file outside tests that runs a statement through sqlx, from the
/// repository root, with how many statements it holds.
const STAYS: [(&str, usize); 8] = [
    ("crates/server/src/db.rs", 4),
    ("crates/server/src/db/template.rs", 1),
    ("crates/server/src/services/changes.rs", 2),
    ("crates/server/src/services/storage.rs", 3),
    ("crates/server/src/services/runs/archive.rs", 2),
    ("crates/server/src/services/memories/index.rs", 1),
    ("crates/server/src/services/memories/search.rs", 1),
    ("crates/server/src/services/memories/lumi.rs", 2),
];

/// Holds the SQL migrator (sqlx's `migrate!` macro), which is not a query.
const MIGRATOR: &str = "crates/migration/src/sql.rs";

/// What starts a sqlx statement on a code line.
const STATEMENT: [&str; 6] = [
    "sqlx::query",
    "sqlx::raw_sql",
    "query_as(",
    "query_as::<",
    "query_scalar(",
    "QueryBuilder",
];

/// The comment that gives a statement's reason.
const REASON: &str = "// sqlx:";

/// One statement found: the file from the repository root, its line (from 1)
/// and the line's text.
struct Hit {
    file: String,
    line: usize,
    text: String,
    reasoned: bool,
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Every `.rs` file under each `crates/*/src`, test folders and test files
/// left out.
fn sources() -> Vec<PathBuf> {
    let mut found = Vec::new();
    for krate in fs::read_dir(root().join("crates")).unwrap() {
        let src = krate.unwrap().path().join("src");
        if src.is_dir() {
            walk(&src, &mut found);
        }
    }
    found.sort();
    found
}

fn walk(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        if path.is_dir() {
            if name != "tests" {
                walk(&path, found);
            }
        } else if name.ends_with(".rs") && name != "tests.rs" && !name.ends_with("_tests.rs") {
            found.push(path);
        }
    }
}

/// The lines before the first inline test module. A `mod tests;` declaration
/// does not cut: `db.rs` declares one above its own statements.
fn before_tests(text: &str) -> Vec<&str> {
    text.lines()
        .take_while(|line| !opens_test_module(line))
        .collect()
}

fn opens_test_module(line: &str) -> bool {
    let line = line.trim();
    let line = line
        .strip_prefix("pub(crate) ")
        .or_else(|| line.strip_prefix("pub "))
        .unwrap_or(line);
    let Some(rest) = line.strip_prefix("mod ") else {
        return false;
    };
    let Some(name) = rest.strip_suffix('{') else {
        return false;
    };
    name.trim().contains("tests")
}

fn is_comment(line: &str) -> bool {
    line.trim_start().starts_with("//")
}

fn is_statement(line: &str) -> bool {
    !is_comment(line) && STATEMENT.iter().any(|s| line.contains(s))
}

/// Whether the unbroken run of comment (and, when asked, attribute) lines
/// directly above `at` holds a reason.
fn reason_above(lines: &[&str], at: usize, attributes: bool) -> bool {
    lines[..at]
        .iter()
        .rev()
        .take_while(|line| {
            let line = line.trim_start();
            line.starts_with("//") || (attributes && line.starts_with("#["))
        })
        .any(|line| line.trim_start().starts_with(REASON))
}

/// The first line of the statement whose call is on line `hit`: up while the
/// line above is part of the same expression.
fn statement_start(lines: &[&str], hit: usize) -> usize {
    let mut start = hit;
    while start > 0 {
        let above = lines[start - 1].trim_end();
        let ends = above.ends_with(';') || above.ends_with('{') || above.ends_with('}');
        if above.trim().is_empty() || is_comment(above) || ends {
            break;
        }
        start -= 1;
    }
    start
}

fn reasoned(lines: &[&str], hit: usize) -> bool {
    let start = statement_start(lines, hit);
    if reason_above(lines, start, false) {
        return true;
    }
    let function = (0..=start)
        .rev()
        .find(|&i| !is_comment(lines[i]) && lines[i].contains("fn "));
    function.is_some_and(|f| reason_above(lines, f, true))
}

fn scan() -> Vec<Hit> {
    let root = root().canonicalize().unwrap();
    let mut hits = Vec::new();
    for path in sources() {
        let text = fs::read_to_string(&path).unwrap();
        let lines = before_tests(&text);
        let file = path.canonicalize().unwrap();
        let file = file
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .to_string();
        for (i, line) in lines.iter().enumerate() {
            if is_statement(line) {
                hits.push(Hit {
                    file: file.clone(),
                    line: i + 1,
                    text: line.trim().to_string(),
                    reasoned: reasoned(&lines, i),
                });
            }
        }
    }
    hits
}

fn counts(hits: &[Hit]) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for hit in hits {
        *counts.entry(hit.file.clone()).or_insert(0) += 1;
    }
    counts
}

fn listing<'a>(hits: impl Iterator<Item = &'a Hit>) -> String {
    hits.map(|h| format!("{}:{}: {}", h.file, h.line, h.text))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Every `crates/….rs` path named in the "What stays on sqlx" section.
fn documented() -> Vec<String> {
    let text = fs::read_to_string(root().join("docs/DATABASE.md")).unwrap();
    let section: Vec<&str> = text
        .lines()
        .skip_while(|line| line.trim_end() != "## What stays on sqlx")
        .skip(1)
        .take_while(|line| !line.starts_with("## "))
        .collect();
    assert!(
        !section.is_empty(),
        "docs/DATABASE.md has no \"## What stays on sqlx\" section"
    );
    let mut paths = Vec::new();
    for line in section {
        let mut rest = line;
        while let Some(at) = rest.find("crates/") {
            let tail = &rest[at..];
            let end = tail
                .find(|c: char| !(c.is_ascii_alphanumeric() || "_/.-".contains(c)))
                .unwrap_or(tail.len());
            let path = &tail[..end];
            if path.ends_with(".rs") {
                paths.push(path.to_string());
            }
            rest = &tail[end.max(1)..];
        }
    }
    paths
}

#[test]
fn every_sqlx_statement_has_its_reason() {
    let hits = scan();
    let bare: Vec<&Hit> = hits.iter().filter(|h| !h.reasoned).collect();
    assert!(
        bare.is_empty(),
        "these sqlx statements have no `{REASON}` line above them or their function:\n{}",
        listing(bare.into_iter())
    );
}

#[test]
fn the_statements_left_are_the_ones_listed() {
    let hits = scan();
    let expected: BTreeMap<String, usize> =
        STAYS.iter().map(|(f, n)| (f.to_string(), *n)).collect();
    assert_eq!(
        counts(&hits),
        expected,
        "the sqlx statements outside tests differ from STAYS; found:\n{}",
        listing(hits.iter())
    );
}

#[test]
fn the_docs_list_the_same_files() {
    let named = documented();
    let missing: Vec<&str> = STAYS
        .iter()
        .map(|(f, _)| *f)
        .filter(|f| !named.iter().any(|n| n == f))
        .collect();
    assert!(
        missing.is_empty(),
        "docs/DATABASE.md, \"What stays on sqlx\", does not name: {missing:?}"
    );
    let extra: Vec<&String> = named
        .iter()
        .filter(|n| n.as_str() != MIGRATOR && !STAYS.iter().any(|(f, _)| f == n))
        .collect();
    assert!(
        extra.is_empty(),
        "docs/DATABASE.md, \"What stays on sqlx\", names files that hold no listed statement: {extra:?}"
    );
}

#[test]
fn the_scan_reads_past_a_test_module_declaration() {
    let hits = scan();
    let db: Vec<&Hit> = hits
        .iter()
        .filter(|h| h.file == "crates/server/src/db.rs")
        .collect();
    assert_eq!(
        db.len(),
        4,
        "db.rs declares `mod tests;` above its statements and should hold four; found:\n{}",
        listing(db.into_iter())
    );
}

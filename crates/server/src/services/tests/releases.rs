//! The releases services (drafts, history, derived releases and writings)
//! are written with SeaORM, typed: no statement stays on sqlx and none runs
//! raw. `Release` and `ReleaseWriting` are read through `TryFrom<Model>` in
//! `releases/rows.rs`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// The files of this part, under `services/`.
const FILES: [&str; 4] = [
    "release_drafts.rs",
    "releases.rs",
    "releases/history.rs",
    "release_writings.rs",
];

/// The sqlx calls and helpers that build or run a statement.
const SQLX: [&str; 5] = [
    "sqlx::query",
    "query_as",
    "query_scalar",
    "QueryBuilder",
    "AssertSqlSafe",
];

/// The SeaORM calls that run a statement written by hand.
const RAW: [&str; 7] = [
    "query_one_raw",
    "query_all_raw",
    "execute_raw",
    "execute_unprepared",
    "from_sql_and_values",
    "from_raw_sql",
    "from_string",
];

fn src() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The file at `file` under `services/`, with any `mod tests` left out.
fn code_of(file: &str) -> String {
    let source = read(&src().join("services").join(file));
    source
        .split("mod tests")
        .next()
        .unwrap_or(&source)
        .to_string()
}

/// The files of this part, keyed by their path under `services/`.
fn sources() -> BTreeMap<String, String> {
    FILES
        .iter()
        .map(|file| (file.to_string(), code_of(file)))
        .collect()
}

fn is_comment(line: &str) -> bool {
    line.trim_start().starts_with("//")
}

/// The code lines (comments left out) of `sources` that contain `needle`.
fn lines_with(sources: &BTreeMap<String, String>, needle: &str) -> Vec<String> {
    let mut hits = Vec::new();
    for (file, source) in sources {
        for (index, line) in source.lines().enumerate() {
            if !is_comment(line) && line.contains(needle) {
                hits.push(format!("{file}:{}: {}", index + 1, line.trim()));
            }
        }
    }
    hits
}

/// The function `name` in `source`, from its signature to the closing
/// brace at its own indentation.
fn function(file: &str, source: &str, name: &str) -> String {
    let lines: Vec<&str> = source.lines().collect();
    let start = lines
        .iter()
        .position(|line| {
            !is_comment(line)
                && (line.contains(&format!("fn {name}(")) || line.contains(&format!("fn {name}<")))
        })
        .unwrap_or_else(|| panic!("{file} has no {name}"));
    let indent = lines[start].len() - lines[start].trim_start().len();
    let closing = format!("{}}}", " ".repeat(indent));
    let end = lines[start..]
        .iter()
        .position(|line| *line == closing)
        .map(|offset| start + offset)
        .unwrap_or_else(|| panic!("{name} in {file} never closes"));
    lines[start..=end].join("\n")
}

fn code_lines(text: &str) -> Vec<&str> {
    text.lines().filter(|line| !is_comment(line)).collect()
}

#[test]
fn nothing_in_the_area_runs_on_sqlx() {
    let sources = sources();
    let left: Vec<String> = SQLX
        .iter()
        .flat_map(|needle| lines_with(&sources, needle))
        .collect();
    assert!(left.is_empty(), "sqlx statements left: {left:#?}");
}

#[test]
fn nothing_in_the_area_runs_raw() {
    let sources = sources();
    let raw: Vec<String> = RAW
        .iter()
        .flat_map(|call| lines_with(&sources, call))
        .collect();
    assert!(raw.is_empty(), "raw statements: {raw:#?}");
}

#[test]
fn sqlx_helpers_are_gone_from_the_area() {
    let sources = sources();
    let mut strays = Vec::new();
    for name in [".pool", "SqliteConnection", "DbBackend", "Statement::"] {
        strays.extend(lines_with(&sources, name));
    }
    assert!(strays.is_empty(), "sqlx helpers still used: {strays:#?}");
}

#[test]
fn release_and_release_writing_do_not_derive_from_row() {
    let sources = sources();
    let derived = lines_with(&sources, "FromRow");
    assert!(derived.is_empty(), "FromRow still used: {derived:#?}");
}

#[test]
fn release_and_release_writing_are_read_through_their_models() {
    let rows = code_of("releases/rows.rs");
    for line in [
        "TryFrom<releases::Model> for Release",
        "TryFrom<release_writings::Model> for ReleaseWriting",
    ] {
        assert!(
            rows.contains(line),
            "releases/rows.rs has `impl {line}`:\n{rows}"
        );
    }
    let releases = code_of("releases.rs");
    assert!(
        code_lines(&releases)
            .iter()
            .any(|line| line.trim().ends_with("mod rows;")),
        "releases.rs declares `mod rows;`"
    );
}

#[test]
fn a_writing_begins_in_one_statement() {
    let file = "release_writings.rs";
    let body = function(file, &code_of(file), "begin");
    let code = code_lines(&body);
    let runs = [
        ".exec(",
        ".exec_without_returning(",
        "query_one(",
        ".one(",
        ".all(",
    ]
    .iter()
    .map(|call| code.iter().filter(|line| line.contains(call)).count())
    .sum::<usize>();
    assert_eq!(runs, 1, "begin runs one statement:\n{body}");
    for part in ["OnConflict", "returning_col", "query_one("] {
        assert!(
            code.iter().any(|line| line.contains(part)),
            "begin is one upsert returning the id ({part}):\n{body}"
        );
    }
}

#[test]
fn ending_a_writing_has_no_raw_line() {
    let file = "release_writings.rs";
    let source = code_of(file);
    let body = function(file, &source, "end_in");
    assert!(
        !body.contains("// Raw:"),
        "end_in carries no `// Raw:` line:\n{body}"
    );
    assert!(
        code_lines(&body)
            .iter()
            .any(|line| line.contains("update_many()")),
        "end_in is a typed update_many:\n{body}"
    );
}

#[test]
fn database_md_no_longer_says_end_in_runs_raw() {
    let doc = read(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/DATABASE.md")
            .canonicalize()
            .expect("docs/DATABASE.md"),
    );
    let raw_about_end_in: Vec<&str> = doc
        .split("\n\n")
        .filter(|paragraph| paragraph.contains("ReleaseWritingService::end_in"))
        .filter(|paragraph| {
            let lower = paragraph.to_lowercase();
            lower.contains("raw") || lower.contains("today's sql")
        })
        .collect();
    assert!(
        raw_about_end_in.is_empty(),
        "DATABASE.md still says end_in runs raw: {raw_about_end_in:#?}"
    );
}

#[test]
fn no_file_of_the_area_passes_500_lines() {
    let long: Vec<String> = sources()
        .iter()
        .map(|(file, source)| (file, source.lines().count()))
        .filter(|(_, count)| *count > 500)
        .map(|(file, count)| format!("{file}: {count} lines"))
        .collect();
    assert!(long.is_empty(), "files past 500 lines: {long:#?}");
}

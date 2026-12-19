//! The runs service's queue, build room, turns and events are written with
//! SeaORM. Two statements stay on sqlx: `mark_events_archived` and
//! `delete_events_batch` in `archive.rs` run on the quiet connection, which
//! has no change hooks, and each says so in a `// sqlx:` line. The test-only
//! `record_turn_result` in `engine.rs` holds no query of its own.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// The files of this part, under `services/`.
const FILES: [&str; 7] = [
    "runs/queue.rs",
    "runs/queued_tasks.rs",
    "runs/measured.rs",
    "runs/rooms.rs",
    "runs/active.rs",
    "runs/turn.rs",
    "runs/archive.rs",
];

/// The file that keeps the two quiet-connection statements.
const ARCHIVE: &str = "runs/archive.rs";

/// The two functions of `archive.rs` that stay on sqlx.
const QUIET: [&str; 2] = ["mark_events_archived", "delete_events_batch"];

/// The SeaORM calls that run a statement written by hand.
const RAW: [&str; 6] = [
    "query_one_raw",
    "query_all_raw",
    "execute_raw",
    "execute_unprepared",
    "from_sql_and_values",
    "from_string",
];

fn src() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The files of this part, keyed by their path under `services/`, with any
/// `mod tests` they hold left out.
fn sources() -> BTreeMap<String, String> {
    let services = src().join("services");
    FILES
        .iter()
        .map(|file| {
            let source = read(&services.join(file));
            let code = source.split("mod tests").next().unwrap_or(&source);
            (file.to_string(), code.to_string())
        })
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

/// The first and last line index of the function `name` in `source`, from
/// its signature to the closing brace at its own indentation.
fn span(file: &str, source: &str, name: &str) -> (usize, usize) {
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
    (start, end)
}

/// The function `name` in `source`, signature to closing brace.
fn function(file: &str, source: &str, name: &str) -> String {
    let (start, end) = span(file, source, name);
    let lines: Vec<&str> = source.lines().collect();
    lines[start..=end].join("\n")
}

/// The function `name` with the comment and attribute lines right above
/// its signature, where a line about the whole function sits.
fn function_with_header(file: &str, source: &str, name: &str) -> String {
    let (mut start, end) = span(file, source, name);
    let lines: Vec<&str> = source.lines().collect();
    while start > 0 {
        let above = lines[start - 1].trim_start();
        if above.starts_with("//") || above.starts_with("#[") {
            start -= 1;
        } else {
            break;
        }
    }
    lines[start..=end].join("\n")
}

fn sqlx_reasons(text: &str) -> usize {
    text.lines()
        .filter(|line| line.trim_start().starts_with("// sqlx:"))
        .count()
}

#[test]
fn only_the_two_quiet_statements_stay_on_sqlx() {
    let sources = sources();
    let left = lines_with(&sources, "sqlx::query");
    let mut outside = Vec::new();
    for hit in &left {
        if !hit.starts_with(ARCHIVE) {
            outside.push(hit.clone());
        }
    }
    assert!(
        outside.is_empty(),
        "sqlx::query outside archive.rs: {outside:#?}"
    );

    let archive = &sources[ARCHIVE];
    let mut inside_quiet = 0;
    for name in QUIET {
        let body = function(ARCHIVE, archive, name);
        let statements = body
            .lines()
            .filter(|line| !is_comment(line) && line.contains("sqlx::query"))
            .count();
        assert_eq!(
            statements, 1,
            "{name} in {ARCHIVE} holds one sqlx::query:\n{body}"
        );
        inside_quiet += statements;
        let with_header = function_with_header(ARCHIVE, archive, name);
        assert_eq!(
            sqlx_reasons(&with_header),
            1,
            "{name} in {ARCHIVE} has one `// sqlx:` line saying why:\n{with_header}"
        );
    }
    let in_archive = left.iter().filter(|hit| hit.starts_with(ARCHIVE)).count();
    assert_eq!(
        in_archive, inside_quiet,
        "archive.rs holds sqlx::query only in {QUIET:?}: {left:#?}"
    );
}

#[test]
fn sqlx_helpers_are_gone_from_the_area() {
    let sources = sources();
    let mut strays = Vec::new();
    for name in [".pool", "FromRow", "QueryBuilder", "AssertSqlSafe"] {
        strays.extend(lines_with(&sources, name));
    }
    let connection: Vec<String> = lines_with(&sources, "SqliteConnection")
        .into_iter()
        .filter(|hit| !hit.starts_with(ARCHIVE))
        .collect();
    strays.extend(connection);
    assert!(strays.is_empty(), "sqlx helpers still used: {strays:#?}");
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
fn no_file_of_the_area_passes_500_lines() {
    let long: Vec<String> = sources()
        .iter()
        .map(|(file, source)| (file, source.lines().count()))
        .filter(|(_, count)| *count > 500)
        .map(|(file, count)| format!("{file}: {count} lines"))
        .collect();
    assert!(long.is_empty(), "files past 500 lines: {long:#?}");
}

#[test]
fn the_run_claim_is_one_guarded_update() {
    let file = "runs/queue.rs";
    let body = function(file, &sources()[file], "claim_with");
    let code: Vec<&str> = body.lines().filter(|line| !is_comment(line)).collect();
    let execs = code.iter().filter(|line| line.contains(".exec(")).count();
    assert_eq!(execs, 1, "claim_with runs one statement:\n{body}");
    assert!(
        code.iter()
            .any(|line| line.contains("Status.eq(\"queued\")")),
        "claim_with is filtered by Status.eq(\"queued\"):\n{body}"
    );
}

#[test]
fn engine_rs_holds_no_query() {
    let file = "engine.rs";
    let source = read(&src().join(file));
    let left: Vec<&str> = source
        .lines()
        .filter(|line| !is_comment(line) && line.contains("sqlx::query"))
        .collect();
    assert!(left.is_empty(), "queries in {file}: {left:#?}");
}

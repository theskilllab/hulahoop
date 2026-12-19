//! The runs service's life, reports and sums are written with SeaORM, with no
//! statement left on sqlx and none run raw. The transaction that creates a run
//! opens on `db.orm`, so the `_in` functions it calls take any SeaORM
//! connection. `resume.rs` holds no query outside its tests.
//!
//! Only the files of this part are read: `runs/queue.rs`, `turn.rs`,
//! `archive.rs`, `rooms.rs` and `active.rs` moved in runs, part 2a, and
//! `runs_queue_turns.rs` pins them.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// The files of this part, under `services/`.
const FILES: [&str; 7] = [
    "runs.rs",
    "runs/life.rs",
    "runs/spend.rs",
    "runs/attempts.rs",
    "runs/reports.rs",
    "runs/sums.rs",
    "runs/rows.rs",
];

/// The functions the run-start transaction calls, by file under `services/`.
const JOINERS: [(&str, &str); 4] = [
    ("runs/life.rs", "create_in"),
    ("issues/workflow.rs", "count_run_in"),
    ("issues/workflow.rs", "let_through_in"),
    ("issues/workflow.rs", "enter_line"),
];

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

/// The files of this part, keyed by their path under `services/`.
fn sources() -> BTreeMap<String, String> {
    let services = src().join("services");
    FILES
        .iter()
        .map(|file| (file.to_string(), read(&services.join(file))))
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

/// The lines of the function `name` in `source`, from its signature to the
/// closing brace at its own indentation.
fn function(file: &str, source: &str, name: &str) -> String {
    let lines: Vec<&str> = source.lines().collect();
    let start = lines
        .iter()
        .position(|line| {
            line.contains(&format!("fn {name}(")) || line.contains(&format!("fn {name}<"))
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

#[test]
fn no_statement_stays_on_sqlx() {
    let left = lines_with(&sources(), "sqlx::");
    assert!(left.is_empty(), "sqlx left in the area: {left:#?}");
}

#[test]
fn sqlx_helpers_are_gone_from_the_area() {
    let sources = sources();
    let mut strays = Vec::new();
    for name in [
        ".pool",
        "FromRow",
        "QueryBuilder",
        "AssertSqlSafe",
        "SqliteConnection",
    ] {
        strays.extend(lines_with(&sources, name));
    }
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
        .map(|(file, source)| {
            let code = source.split("mod tests").next().unwrap_or(source);
            (file, code.lines().count())
        })
        .filter(|(_, count)| *count > 500)
        .map(|(file, count)| format!("{file}: {count} lines"))
        .collect();
    assert!(long.is_empty(), "files past 500 lines: {long:#?}");
}

#[test]
fn the_run_start_transaction_opens_on_sea_orm() {
    let file = "engine/runs.rs";
    let source = read(&src().join(file));
    let code: Vec<&str> = source.lines().filter(|line| !is_comment(line)).collect();
    let sqlx: Vec<&&str> = code
        .iter()
        .filter(|line| line.contains("pool.begin()") || line.contains("pool.acquire()"))
        .collect();
    assert!(
        sqlx.is_empty(),
        "sqlx transactions left in {file}: {sqlx:#?}"
    );
    assert!(
        code.iter().any(|line| line.contains("db.orm.begin()")),
        "{file} opens the run-start transaction on db.orm"
    );
}

#[test]
fn the_in_functions_take_any_sea_orm_connection() {
    let services = src().join("services");
    for (file, name) in JOINERS {
        let body = function(file, &read(&services.join(file)), name);
        assert!(
            body.contains("ConnectionTrait") && !body.contains("sqlx::"),
            "{name} in {file} is generic over ConnectionTrait and holds no sqlx:\n{body}"
        );
    }
}

#[test]
fn resume_rs_holds_no_query_outside_its_tests() {
    let source = read(&src().join("resume.rs"));
    let code = source
        .split("mod tests")
        .next()
        .expect("resume.rs has code");
    let left: Vec<&str> = code
        .lines()
        .filter(|line| !is_comment(line) && line.contains("sqlx::"))
        .collect();
    assert!(left.is_empty(), "queries in resume.rs: {left:#?}");
}

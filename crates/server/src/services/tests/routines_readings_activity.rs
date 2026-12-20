//! Routines, routine firings, run readings, remedies and the activity log
//! are written with SeaORM, typed: no statement stays on sqlx and none runs
//! raw, the moments statement included. Their row types are read through
//! `TryFrom<Model>` or `FromQueryResult`, never `sqlx::FromRow`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// The files of this part, under `services/`.
const FILES: [&str; 9] = [
    "routines.rs",
    "routines/firings.rs",
    "routines/rows.rs",
    "run_readings.rs",
    "run_readings/rows.rs",
    "remedies.rs",
    "agent_activity.rs",
    "agent_activity/moments.rs",
    "agent_activity/words.rs",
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

/// The file at `file` under `services/`, with any `mod tests` left out; a
/// file not written yet reads as empty (`the_area_has_its_new_modules` says so).
fn code_of(file: &str) -> String {
    let path = src().join("services").join(file);
    if !path.is_file() {
        return String::new();
    }
    let source = read(&path);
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

/// How many code lines of `body` contain `needle`.
fn count(body: &str, needle: &str) -> usize {
    code_lines(body)
        .iter()
        .filter(|line| line.contains(needle))
        .count()
}

#[test]
fn the_area_has_its_new_modules() {
    let missing: Vec<&str> = ["run_readings/rows.rs", "agent_activity/moments.rs"]
        .into_iter()
        .filter(|file| !src().join("services").join(file).is_file())
        .collect();
    assert!(missing.is_empty(), "new modules missing: {missing:#?}");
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
fn no_row_type_derives_from_row() {
    let mut sources = sources();
    sources.insert(
        "../routines/routine.rs".to_string(),
        read(&src().join("routines/routine.rs")),
    );
    let derived = lines_with(&sources, "FromRow");
    assert!(derived.is_empty(), "FromRow still used: {derived:#?}");
}

#[test]
fn routines_and_readings_are_read_through_their_models() {
    for (file, line) in [
        ("routines/rows.rs", "for Routine "),
        ("routines/rows.rs", "for RoutineFiring "),
        ("run_readings/rows.rs", "for RunReading "),
    ] {
        let rows = code_of(file);
        assert!(
            code_lines(&rows)
                .iter()
                .any(|code| code.contains("TryFrom<") && code.contains(line)),
            "{file} has `impl TryFrom<..Model> {line}`:\n{rows}"
        );
    }
    let readings = code_of("run_readings.rs");
    assert!(
        code_lines(&readings)
            .iter()
            .any(|line| line.trim().ends_with("mod rows;")),
        "run_readings.rs declares `mod rows;`"
    );
}

#[test]
fn claim_due_is_one_guarded_update() {
    let file = "routines.rs";
    let body = function(file, &code_of(file), "claim_due");
    assert_eq!(
        count(&body, ".exec("),
        1,
        "claim_due runs one statement:\n{body}"
    );
    for part in [
        "update_many()",
        "NextFireAt.eq(stamp(expected))",
        "Active.eq(1)",
        "DeletedAt.is_null()",
        "rows_affected == 1",
    ] {
        assert_eq!(count(&body, part), 1, "claim_due holds `{part}`:\n{body}");
    }
}

#[test]
fn a_firing_starts_with_one_insert() {
    let file = "routines/firings.rs";
    let source = code_of(file);
    let insert = function(file, &source, "insert");
    assert!(
        insert.contains("once: bool"),
        "insert takes `once: bool`:\n{insert}"
    );
    assert_eq!(
        count(&insert, "exec_without_returning"),
        1,
        "insert runs one statement:\n{insert}"
    );
    assert_eq!(
        count(&insert, ".exec("),
        0,
        "insert never reads the row back:\n{insert}"
    );
    assert!(
        count(&insert, "do_nothing()") == 1 && count(&insert, "OnConflict::new()") == 1,
        "insert skips a conflict with the untargeted do_nothing:\n{insert}"
    );
    let start = function(file, &source, "start");
    assert_eq!(
        count(&start, ".exec"),
        0,
        "start runs nothing itself:\n{start}"
    );
    assert_eq!(
        count(&start, "insert(firing, true)"),
        1,
        "start is one insert that skips a conflict:\n{start}"
    );
    let record = function(file, &source, "record");
    assert_eq!(
        count(&record, "insert(firing, false)"),
        1,
        "record is one plain insert:\n{record}"
    );
}

#[test]
fn the_firing_joiners_have_no_raw_line() {
    let file = "routines/firings.rs";
    let source = code_of(file);
    assert!(
        !source.contains("// Raw:"),
        "{file} carries no `// Raw:` line:\n{source}"
    );
    let running = function(file, &source, "running_in");
    assert!(
        count(&running, "RoutineFirings::find()") == 1 && count(&running, ".one(connection)") == 1,
        "running_in is a typed read:\n{running}"
    );
    let finish = function(file, &source, "finish_in");
    assert!(
        count(&finish, "update_many()") == 1 && count(&finish, ".exec(connection)") == 1,
        "finish_in is a typed update_many:\n{finish}"
    );
}

#[test]
fn the_moments_statement_is_built() {
    let moments = code_of("agent_activity/moments.rs");
    for part in ["WithClause", "query_all("] {
        assert!(
            count(&moments, part) >= 1,
            "agent_activity/moments.rs builds the statement ({part}):\n{moments}"
        );
    }
    let activity = code_of("agent_activity.rs");
    assert_eq!(
        count(&activity, "const MOMENTS"),
        0,
        "agent_activity.rs keeps no MOMENTS string"
    );
    assert_eq!(
        count(&activity, "fn push_ids"),
        0,
        "agent_activity.rs keeps no push_ids"
    );
}

#[test]
fn database_md_no_longer_says_the_firing_joiners_run_raw() {
    let doc = read(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/DATABASE.md")
            .canonicalize()
            .expect("docs/DATABASE.md"),
    );
    assert!(
        !doc.contains("from_raw_sql"),
        "DATABASE.md still names from_raw_sql"
    );
    let raw_about_joiners: Vec<&str> = doc
        .split("\n\n")
        .filter(|paragraph| paragraph.contains("running_in"))
        .filter(|paragraph| {
            let lower = paragraph.to_lowercase();
            lower.contains("raw") || lower.contains("today's sql")
        })
        .collect();
    assert!(
        raw_about_joiners.is_empty(),
        "DATABASE.md still says running_in runs raw: {raw_about_joiners:#?}"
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

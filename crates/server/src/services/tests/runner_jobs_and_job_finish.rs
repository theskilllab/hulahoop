//! The runner jobs service is written with SeaORM, and the four transactions
//! that touch a runner job or wait on one open on `db.orm`. Their joiners
//! take a SeaORM connection. Three of them belong to areas not moved yet
//! (routines, releases) and run their SQL through SeaORM's raw interface,
//! each with one `// Raw:` line saying why.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// The files of the runner jobs service, under `services/`.
const MOVED: [&str; 4] = [
    "runner_jobs.rs",
    "runner_jobs/claim.rs",
    "runner_jobs/active.rs",
    "runner_jobs/rows.rs",
];

/// The four openers, by file under `src/`.
const OPENERS: [(&str, &str); 4] = [
    ("engine/runner_api.rs", "complete_job"),
    ("engine/lumi_questions.rs", "ask_for_lumi"),
    ("routines/clock.rs", "expire_stuck"),
    ("services/release_writings.rs", "fail"),
];

/// The nine functions that join one of the four transactions, by file under
/// `src/`.
const JOINERS: [(&str, &str); 9] = [
    ("services/runner_jobs.rs", "finish_in"),
    ("services/runner_jobs.rs", "expire_queued_in"),
    ("services/comments.rs", "add_in"),
    ("services/lumi_messages.rs", "reply_in"),
    ("services/lumi_messages.rs", "report_in"),
    (
        "services/issues/lumi_questions.rs",
        "claim_lumi_question_in",
    ),
    ("services/routines/firings.rs", "running_in"),
    ("services/routines/firings.rs", "finish_in"),
    ("services/release_writings.rs", "end_in"),
];

/// The joiners that run raw, by file under `src/`.
const RAW_JOINERS: [(&str, &str); 3] = [
    ("services/routines/firings.rs", "running_in"),
    ("services/routines/firings.rs", "finish_in"),
    ("services/release_writings.rs", "end_in"),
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

/// The file at `path` under `src/`. Tests sit in `tests/` folders, so a
/// source file holds no test code.
fn code(path: &str) -> String {
    let full = src().join(path);
    fs::read_to_string(&full).unwrap_or_else(|e| panic!("{}: {e}", full.display()))
}

fn is_comment(line: &str) -> bool {
    line.trim_start().starts_with("//")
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

/// The function `name` in `file`, signature to closing brace.
fn function(file: &str, name: &str) -> String {
    let source = code(file);
    let (start, end) = span(file, &source, name);
    let lines: Vec<&str> = source.lines().collect();
    lines[start..=end].join("\n")
}

/// The function `name` with the comment and attribute lines right above its
/// signature.
fn function_with_header(file: &str, name: &str) -> String {
    let source = code(file);
    let (mut start, end) = span(file, &source, name);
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

/// The name of the function a line sits in: the nearest `fn` above it.
fn enclosing(lines: &[&str], at: usize) -> String {
    lines[..=at]
        .iter()
        .rev()
        .find_map(|line| {
            let after = line.split("fn ").nth(1).filter(|_| !is_comment(line))?;
            let name: String = after
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            (!name.is_empty()).then_some(name)
        })
        .unwrap_or_default()
}

fn code_lines_with(text: &str, needle: &str) -> usize {
    text.lines()
        .filter(|line| !is_comment(line) && line.contains(needle))
        .count()
}

#[test]
fn the_runner_jobs_service_holds_no_sqlx() {
    let mut strays = Vec::new();
    for file in MOVED {
        let source = code(&format!("services/{file}"));
        for (index, line) in source.lines().enumerate() {
            if is_comment(line) {
                continue;
            }
            for needle in [
                "sqlx::query",
                ".pool",
                "FromRow",
                "AssertSqlSafe",
                "SqliteConnection",
            ] {
                if line.contains(needle) {
                    strays.push(format!("{file}:{}: {}", index + 1, line.trim()));
                }
            }
        }
    }
    assert!(strays.is_empty(), "sqlx left: {strays:#?}");
}

#[test]
fn the_four_openers_begin_on_the_orm() {
    for (file, name) in OPENERS {
        let body = function(file, name);
        assert!(
            code_lines_with(&body, "orm.begin()") > 0,
            "{name} in {file} opens on db.orm:\n{body}"
        );
        assert_eq!(
            code_lines_with(&body, "pool.begin()"),
            0,
            "{name} in {file} no longer opens on the pool:\n{body}"
        );
    }
}

#[test]
fn the_nine_joiners_take_a_seaorm_connection() {
    for (file, name) in JOINERS {
        let body = function(file, name);
        assert!(
            body.contains("ConnectionTrait"),
            "{name} in {file} takes a ConnectionTrait:\n{body}"
        );
        assert_eq!(
            code_lines_with(&body, "sqlx::"),
            0,
            "{name} in {file} uses no sqlx:\n{body}"
        );
        assert_eq!(
            code_lines_with(&body, "SqliteConnection"),
            0,
            "{name} in {file} takes no sqlx connection:\n{body}"
        );
    }
}

#[test]
fn the_pass_through_functions_take_the_orm_transaction() {
    for (file, name) in [
        ("lumi.rs", "lumi_complete"),
        ("release_notes/complete.rs", "release_notes_complete"),
        ("routines/firing.rs", "routine_complete"),
    ] {
        let body = function(file, name);
        assert!(
            body.contains("&DatabaseTransaction"),
            "{name} in {file} takes a &DatabaseTransaction:\n{body}"
        );
        assert!(
            !body.contains("sqlx::Transaction") && !body.contains("Transaction<'"),
            "{name} in {file} takes no sqlx transaction:\n{body}"
        );
    }
}

/// Every raw call in the files the joiners sit in, by file and function.
fn raw_calls() -> BTreeMap<(String, String), usize> {
    let mut files: Vec<String> = JOINERS.iter().map(|(file, _)| file.to_string()).collect();
    files.extend(MOVED.iter().map(|file| format!("services/{file}")));
    files.push("services/routines/rows.rs".to_string());
    files.sort();
    files.dedup();
    let mut found = BTreeMap::new();
    for file in files {
        let source = code(&file);
        let lines: Vec<&str> = source.lines().collect();
        for (index, line) in lines.iter().enumerate() {
            if !is_comment(line) && RAW.iter().any(|call| line.contains(call)) {
                *found
                    .entry((file.clone(), enclosing(&lines, index)))
                    .or_default() += 1;
            }
        }
    }
    found
}

#[test]
fn exactly_the_three_waiting_joiners_run_raw() {
    let places: Vec<(String, String)> = raw_calls().into_keys().collect();
    let mut wanted: Vec<(String, String)> = RAW_JOINERS
        .iter()
        .map(|(file, name)| (file.to_string(), name.to_string()))
        .collect();
    wanted.sort();
    assert_eq!(places, wanted, "the functions that run raw");
}

#[test]
fn each_raw_joiner_says_why_in_one_line() {
    for (file, name) in RAW_JOINERS {
        let text = function_with_header(file, name);
        let reasons = text
            .lines()
            .filter(|line| line.trim_start().starts_with("// Raw:"))
            .count();
        assert_eq!(
            reasons, 1,
            "{name} in {file} has one `// Raw:` line:\n{text}"
        );
    }
}

#[test]
fn the_new_row_conversions_exist() {
    for file in ["services/runner_jobs/rows.rs", "services/routines/rows.rs"] {
        let source = code(file);
        assert!(
            source.contains("TryFrom<"),
            "{file} converts an entity model"
        );
    }
}

#[test]
fn the_job_claim_keeps_its_guarded_update() {
    let file = "services/runner_jobs/claim.rs";
    let body = function(file, "claim");
    let code: Vec<&str> = body.lines().filter(|line| !is_comment(line)).collect();
    let update = code
        .iter()
        .position(|line| line.contains("update_many()"))
        .unwrap_or_else(|| panic!("claim updates with update_many:\n{body}"));
    let exec = code[update..]
        .iter()
        .position(|line| line.contains(".exec("))
        .map(|offset| update + offset)
        .unwrap_or_else(|| panic!("claim's update runs with .exec:\n{body}"));
    assert!(
        code[update..=exec]
            .iter()
            .any(|line| line.contains("Status.eq(\"queued\")")),
        "claim's update is filtered by Status.eq(\"queued\"):\n{body}"
    );
    assert!(
        code[exec..]
            .iter()
            .any(|line| line.contains("rows_affected")),
        "claim checks the update's rows_affected:\n{body}"
    );
}

#[test]
fn no_file_of_the_service_passes_500_lines() {
    let long: Vec<String> = MOVED
        .iter()
        .map(|file| (file, code(&format!("services/{file}")).lines().count()))
        .filter(|(_, count)| *count > 500)
        .map(|(file, count)| format!("{file}: {count} lines"))
        .collect();
    assert!(long.is_empty(), "files past 500 lines: {long:#?}");
}

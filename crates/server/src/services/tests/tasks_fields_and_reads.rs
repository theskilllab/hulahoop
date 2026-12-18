//! The tasks service's fields and reads are written with SeaORM, with no
//! statement left on sqlx. A statement that sea-query cannot express runs raw
//! through SeaORM with a `// Raw:` line right above it; none is expected.
//!
//! Only the files of this part are read: `issues/workflow.rs`,
//! `issues/merges.rs` and `issues/lumi_questions.rs` move later.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// The files of this part, under `services/`.
const FILES: [&str; 6] = [
    "issues.rs",
    "issues/fields.rs",
    "issues/reads.rs",
    "issues/repo_choice.rs",
    "issues/onboarding.rs",
    "issues/rows.rs",
];

/// The files outside the service that open a transaction for its `_in`
/// functions, under `src/`.
const OPENERS: [&str; 3] = ["tenancy.rs", "repo_choice.rs", "split_proposals/pieces.rs"];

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
    let left = lines_with(&sources(), "sqlx::query");
    assert!(
        left.is_empty(),
        "the sqlx::query statements left: {left:#?}"
    );
}

#[test]
fn sqlx_helpers_are_gone_from_the_area() {
    let sources = sources();
    let mut strays = Vec::new();
    for name in [
        "AssertSqlSafe",
        "QueryBuilder",
        "SqliteConnection",
        "fetch_one",
        "fetch_optional",
        "fetch_all",
        ".pool",
    ] {
        strays.extend(lines_with(&sources, name));
    }
    assert!(strays.is_empty(), "sqlx helpers still used: {strays:#?}");
}

#[test]
fn a_raw_statement_says_why_on_the_line_above() {
    let mut unexplained = Vec::new();
    for (file, source) in sources() {
        let lines: Vec<&str> = source.lines().collect();
        for (index, line) in lines.iter().enumerate() {
            let raw = [
                "query_one_raw",
                "query_all_raw",
                "execute_raw",
                "execute_unprepared",
                "from_sql_and_values",
                "from_string",
            ]
            .iter()
            .any(|call| line.contains(call));
            let said = index > 0 && lines[index - 1].trim_start().starts_with("// Raw:");
            if !is_comment(line) && raw && !said {
                unexplained.push(format!("{file}:{}: {}", index + 1, line.trim()));
            }
        }
    }
    assert!(
        unexplained.is_empty(),
        "raw statements without a `// Raw:` line: {unexplained:#?}"
    );
}

#[test]
fn the_onboarding_task_is_filed_by_one_statement() {
    let file = "issues/onboarding.rs";
    let body = function(
        file,
        &read(&src().join("services").join(file)),
        "create_onboarding",
    );
    assert!(
        body.contains("select_from") && body.contains("exists"),
        "create_onboarding stays one insert … select … where not exists:\n{body}"
    );
}

#[test]
fn the_openers_take_their_transactions_from_sea_orm() {
    let mut left = Vec::new();
    for file in OPENERS {
        let source = read(&src().join(file));
        for (index, line) in source.lines().enumerate() {
            let sqlx = ["pool.begin()", "pool.acquire()"]
                .iter()
                .any(|call| line.contains(call));
            if !is_comment(line) && sqlx {
                left.push(format!("{file}:{}: {}", index + 1, line.trim()));
            }
        }
    }
    assert!(left.is_empty(), "sqlx transactions left: {left:#?}");
}

#[test]
fn the_in_functions_take_any_sea_orm_connection() {
    let services = src().join("services");
    for (file, name) in [
        ("issues/fields.rs", "set_repo_in"),
        ("issues/fields.rs", "leave_repo_in"),
        ("issues/repo_choice.rs", "set_repo_choice_in"),
        ("issues/repo_choice.rs", "forget_repo_choice_in"),
        ("repos.rs", "delete_in"),
        ("memories/repository.rs", "forget_repository_in"),
    ] {
        let body = function(file, &read(&services.join(file)), name);
        assert!(
            body.contains("ConnectionTrait"),
            "{name} in {file} is generic over ConnectionTrait:\n{body}"
        );
    }
}

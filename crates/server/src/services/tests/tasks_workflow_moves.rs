//! What the workflow writes on a task is written with SeaORM. Four statements
//! stay on sqlx because they join a transaction whose opener belongs to runs:
//! `count_run_in`, `let_through_in` and `enter_line` (runs, part 1) and
//! `claim_lumi_question_in` (runs, part 2), each with a `// sqlx:` line saying
//! so. Nothing in the area runs raw, and `tasks.rs` holds no query outside its
//! tests.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// The files of this part, under `services/`.
const FILES: [&str; 3] = [
    "issues/workflow.rs",
    "issues/merges.rs",
    "issues/lumi_questions.rs",
];

/// The functions left on sqlx, by file, with the sub-task that moves each.
const LEFT: [(&str, &str, &str); 4] = [
    ("issues/workflow.rs", "count_run_in", "sub-task 14"),
    ("issues/workflow.rs", "let_through_in", "sub-task 14"),
    ("issues/workflow.rs", "enter_line", "sub-task 14"),
    (
        "issues/lumi_questions.rs",
        "claim_lumi_question_in",
        "sub-task 15",
    ),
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

/// Every code line of the area holding `needle`, counted by file and
/// function.
fn hits(needle: &str) -> BTreeMap<(String, String), usize> {
    let mut found = BTreeMap::new();
    for (file, source) in sources() {
        let lines: Vec<&str> = source.lines().collect();
        for (index, line) in lines.iter().enumerate() {
            if !is_comment(line) && line.contains(needle) {
                *found
                    .entry((file.clone(), enclosing(&lines, index)))
                    .or_default() += 1;
            }
        }
    }
    found
}

/// The code lines (comments left out) of the area that contain `needle`.
fn lines_with(needle: &str) -> Vec<String> {
    let mut found = Vec::new();
    for (file, source) in sources() {
        for (index, line) in source.lines().enumerate() {
            if !is_comment(line) && line.contains(needle) {
                found.push(format!("{file}:{}: {}", index + 1, line.trim()));
            }
        }
    }
    found
}

#[test]
fn only_the_four_statements_that_join_a_runs_transaction_stay_on_sqlx() {
    let wanted: BTreeMap<(String, String), usize> = LEFT
        .iter()
        .map(|(file, name, _)| ((file.to_string(), name.to_string()), 1))
        .collect();
    assert_eq!(
        hits("sqlx::query"),
        wanted,
        "the sqlx::query statements left"
    );
}

/// The comment lines from the doc block above `name`'s signature down to its
/// `sqlx::query`: where its reason may sit.
fn reasons_of(source: &str, name: &str) -> Vec<String> {
    let lines: Vec<&str> = source.lines().collect();
    let signature = lines
        .iter()
        .position(|line| !is_comment(line) && line.contains(&format!("fn {name}(")))
        .unwrap_or_else(|| panic!("no fn {name}"));
    let start = lines[..signature]
        .iter()
        .rev()
        .take_while(|line| is_comment(line) || line.trim_start().starts_with("#["))
        .count();
    let statement = lines[signature..]
        .iter()
        .position(|line| line.contains("sqlx::query"))
        .map(|offset| signature + offset)
        .unwrap_or_else(|| panic!("{name} has no sqlx::query"));
    lines[signature - start..statement]
        .iter()
        .filter(|line| line.trim_start().starts_with("// sqlx:"))
        .map(|line| line.trim().to_string())
        .collect()
}

#[test]
fn each_statement_left_says_why_and_which_sub_task_moves_it() {
    let sources = sources();
    for (file, name, sub_task) in LEFT {
        let reasons = reasons_of(&sources[file], name);
        assert_eq!(
            reasons.len(),
            1,
            "one `// sqlx:` line for {name} in {file}: {reasons:#?}"
        );
        assert!(
            reasons[0].contains(sub_task),
            "{name}'s reason names {sub_task}: {}",
            reasons[0]
        );
    }
}

#[test]
fn the_moved_statements_run_on_sea_orm() {
    let mut strays = Vec::new();
    for needle in [
        ".pool",
        "FromRow",
        "query_as",
        "query_scalar",
        "QueryBuilder",
        "AssertSqlSafe",
    ] {
        strays.extend(lines_with(needle));
    }
    assert!(strays.is_empty(), "sqlx still used: {strays:#?}");
    assert!(
        !lines_with("db.orm").is_empty(),
        "nothing in the area runs on db.orm"
    );
}

#[test]
fn nothing_in_the_area_runs_raw() {
    let mut raw = Vec::new();
    for call in [
        "query_one_raw",
        "query_all_raw",
        "execute_raw",
        "execute_unprepared",
        "from_sql_and_values",
        "from_string",
    ] {
        raw.extend(lines_with(call));
    }
    assert!(raw.is_empty(), "raw statements: {raw:#?}");
}

#[test]
fn tasks_rs_holds_no_query_outside_its_tests() {
    let source = read(&src().join("tasks.rs"));
    let code = source.split("mod tests").next().expect("tasks.rs has code");
    let left: Vec<&str> = code
        .lines()
        .filter(|line| !is_comment(line) && line.contains("sqlx::"))
        .collect();
    assert!(left.is_empty(), "queries in tasks.rs: {left:#?}");
}

#[test]
fn the_shared_update_helpers_are_open_to_the_issues_service() {
    let source = read(&src().join("services/issues/fields.rs"));
    for name in ["update", "touch", "finished"] {
        assert!(
            source.contains(&format!("pub(super) fn {name}(")),
            "fields.rs shares {name} with the rest of the issues service"
        );
    }
}

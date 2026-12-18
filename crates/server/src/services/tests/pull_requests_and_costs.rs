//! The pull request and cost services are written with SeaORM and hold no
//! sqlx at all, and no statement runs raw: every query in them can be said
//! with the query builder. The one transaction in the area, deleting a batch
//! of review comments, is opened on SeaORM.
//!
//! The sources are read when the test runs, not compiled in, so files the
//! move adds (`rows.rs`) are found without naming them first.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

fn services() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src/services")
}

/// `pull_requests.rs`, `costs.rs` and every source file under their folders,
/// tests left out, keyed by its path under `services/`.
fn sources() -> BTreeMap<String, String> {
    let root = services();
    let mut found = BTreeMap::new();
    for area in ["pull_requests", "costs"] {
        let top = root.join(format!("{area}.rs"));
        found.insert(
            format!("{area}.rs"),
            fs::read_to_string(&top).unwrap_or_else(|e| panic!("{}: {e}", top.display())),
        );
        collect(&root, &root.join(area), &mut found);
    }
    found
}

fn collect(root: &Path, dir: &Path, found: &mut BTreeMap<String, String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name != "tests") {
                collect(root, &path, found);
            }
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            let name = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            found.insert(name, fs::read_to_string(&path).unwrap());
        }
    }
}

fn is_comment(line: &str) -> bool {
    line.trim_start().starts_with("//")
}

/// Every non-comment line of the area that contains one of `needles`.
fn lines_with(needles: &[&str]) -> Vec<String> {
    let mut hits = Vec::new();
    for (file, source) in sources() {
        for (index, line) in source.lines().enumerate() {
            if !is_comment(line) && needles.iter().any(|needle| line.contains(needle)) {
                hits.push(format!("{file}:{}: {}", index + 1, line.trim()));
            }
        }
    }
    hits
}

/// The lines of the function `name` in `file`, from its signature to the
/// closing brace at its own indentation.
fn function<'s>(file: &str, source: &'s str, name: &str) -> Vec<&'s str> {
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
    lines[start..=end].to_vec()
}

#[test]
fn the_area_holds_no_sqlx() {
    let left = lines_with(&["sqlx"]);
    assert!(
        left.is_empty(),
        "these lines still use sqlx:\n{}",
        left.join("\n")
    );
}

#[test]
fn no_statement_runs_raw() {
    let left = lines_with(&[
        "execute_raw",
        "query_one_raw",
        "query_all_raw",
        "execute_unprepared",
        "Statement::from_sql_and_values",
    ]);
    assert!(
        left.is_empty(),
        "these lines run a raw statement:\n{}",
        left.join("\n")
    );
}

#[test]
fn deleting_review_comments_opens_a_sea_orm_transaction() {
    let file = "pull_requests/comments.rs";
    let source = sources()
        .remove(file)
        .unwrap_or_else(|| panic!("no {file} under services/"));
    let body = function(file, &source, "delete_comments").join("\n");
    assert!(
        body.contains("orm.begin()"),
        "delete_comments opens its transaction on SeaORM:\n{body}"
    );
    assert!(
        !body.contains("pool.begin()"),
        "delete_comments no longer opens a sqlx transaction:\n{body}"
    );
}

#[test]
fn the_row_conversions_sit_beside_the_services() {
    let missing: Vec<&str> = ["pull_requests/rows.rs", "costs/rows.rs"]
        .into_iter()
        .filter(|file| !services().join(file).is_file())
        .collect();
    assert!(missing.is_empty(), "missing: {missing:?}");
}

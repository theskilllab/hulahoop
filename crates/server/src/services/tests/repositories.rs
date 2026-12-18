//! The repositories service is written with SeaORM. One statement stays on
//! sqlx: `delete_in`, which joins the transaction `unlink_repo` opens on sqlx,
//! with a `// sqlx:` line saying so. The two schema reads in
//! `environments_in_use` run raw through SeaORM, because the schema itself
//! has no entity, each with a `// Raw:` line.
//!
//! The sources are read when the test runs, not compiled in, so files the
//! move adds (`rows.rs`) are found without naming them first.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

fn services() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src/services")
}

/// `repos.rs` and every source file under `repos/`, tests left out, keyed by
/// its path under `services/`.
fn sources() -> BTreeMap<String, String> {
    let root = services();
    let mut found = BTreeMap::new();
    let top = root.join("repos.rs");
    found.insert(
        "repos.rs".to_string(),
        fs::read_to_string(&top).unwrap_or_else(|e| panic!("{}: {e}", top.display())),
    );
    collect(&root, &root.join("repos"), &mut found);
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

/// The lines of comments and attributes right above a function signature.
fn above(lines: &[&str], signature: usize) -> Vec<String> {
    lines[..signature]
        .iter()
        .rev()
        .take_while(|line| is_comment(line) || line.trim_start().starts_with("#["))
        .map(|line| line.trim().to_string())
        .collect()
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

fn source_of(file: &str) -> String {
    sources()
        .remove(file)
        .unwrap_or_else(|| panic!("no {file} under services/"))
}

#[test]
fn only_delete_in_stays_on_sqlx() {
    let mut hits: BTreeMap<(String, String), usize> = BTreeMap::new();
    for (file, source) in sources() {
        let lines: Vec<&str> = source.lines().collect();
        for (index, line) in lines.iter().enumerate() {
            if !is_comment(line) && line.contains("sqlx::query") {
                *hits
                    .entry((file.clone(), enclosing(&lines, index)))
                    .or_default() += 1;
            }
        }
    }
    let wanted = BTreeMap::from([(("repos.rs".to_string(), "delete_in".to_string()), 1)]);
    assert_eq!(hits, wanted, "the sqlx::query statements left");
}

#[test]
fn delete_in_says_why_it_stays_on_sqlx() {
    let source = source_of("repos.rs");
    let lines: Vec<&str> = source.lines().collect();
    let signature = lines
        .iter()
        .position(|line| line.contains("fn delete_in("))
        .expect("repos.rs has delete_in");
    let reasons: Vec<String> = above(&lines, signature)
        .into_iter()
        .filter(|line| line.starts_with("// sqlx:"))
        .collect();
    assert_eq!(
        reasons.len(),
        1,
        "one `// sqlx:` line sits above delete_in: {:#?}",
        above(&lines, signature)
    );
}

#[test]
fn sqlx_helpers_are_left_only_where_delete_in_needs_them() {
    let mut strays = Vec::new();
    for (file, source) in sources() {
        for (index, line) in source.lines().enumerate() {
            if is_comment(line) {
                continue;
            }
            for name in [
                "AssertSqlSafe",
                "QueryBuilder",
                "sqlx::FromRow",
                "SqliteConnection",
            ] {
                let allowed = name == "SqliteConnection" && file == "repos.rs";
                if line.contains(name) && !allowed {
                    strays.push(format!("{file}:{}: {}", index + 1, line.trim()));
                }
            }
        }
    }
    assert!(strays.is_empty(), "sqlx helpers still used: {strays:#?}");
}

#[test]
fn the_area_opens_its_transactions_on_sea_orm() {
    for (file, name) in [
        ("repos/onboarding.rs", "record_found"),
        ("repos/settings.rs", "set_by_person"),
    ] {
        let source = source_of(file);
        let body = function(file, &source, name).join("\n");
        assert!(
            body.contains("orm.begin()"),
            "{name} opens its transaction on SeaORM:\n{body}"
        );
        assert!(
            !body.contains("pool.begin()"),
            "{name} no longer opens a sqlx transaction:\n{body}"
        );
    }
}

/// Every raw SeaORM call in the area, by file and function.
fn raw_calls() -> BTreeMap<(String, String), usize> {
    let mut hits = BTreeMap::new();
    for (file, source) in sources() {
        let lines: Vec<&str> = source.lines().collect();
        for (index, line) in lines.iter().enumerate() {
            let raw = [
                "query_one_raw",
                "query_all_raw",
                "execute_raw",
                "execute_unprepared",
            ]
            .iter()
            .any(|call| line.contains(call));
            if !is_comment(line) && raw {
                *hits
                    .entry((file.clone(), enclosing(&lines, index)))
                    .or_default() += 1;
            }
        }
    }
    hits
}

#[test]
fn only_the_two_schema_reads_run_raw() {
    let wanted = BTreeMap::from([(
        ("repos.rs".to_string(), "environments_in_use".to_string()),
        2,
    )]);
    assert_eq!(raw_calls(), wanted, "the raw SeaORM calls left");
}

#[test]
fn each_schema_read_says_why_it_runs_raw() {
    let source = source_of("repos.rs");
    let body = function("repos.rs", &source, "environments_in_use");
    let mut reasons = 0;
    let mut calls = 0;
    let mut unexplained = Vec::new();
    for line in &body {
        if is_comment(line) {
            if line.trim_start().starts_with("// Raw:") {
                reasons += 1;
            }
            continue;
        }
        if line.contains("query_one_raw") {
            calls += 1;
            if reasons == 0 {
                unexplained.push(line.trim().to_string());
            }
            reasons = 0;
        }
    }
    assert_eq!(
        calls,
        2,
        "environments_in_use reads the schema through query_one_raw twice:\n{}",
        body.join("\n")
    );
    assert!(
        unexplained.is_empty(),
        "each query_one_raw has a `// Raw:` line before it:\n{}",
        body.join("\n")
    );
}

#[test]
fn the_row_conversions_sit_beside_the_service() {
    assert!(
        services().join("repos/rows.rs").is_file(),
        "missing: repos/rows.rs"
    );
}

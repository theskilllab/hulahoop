//! The task links service is written with SeaORM, with no statement left on
//! sqlx. A statement that sea-query cannot express runs raw through SeaORM
//! with a `// Raw:` line right above it; none is expected.
//!
//! The sources are read when the test runs, not compiled in, so files the
//! move adds (`reach.rs`, `rows.rs`) are found without naming them first.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

fn services() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src/services")
}

/// `issue_links.rs` and every source file under `issue_links/`, tests left
/// out, keyed by its path under `services/`.
fn sources() -> BTreeMap<String, String> {
    let root = services();
    let mut found = BTreeMap::new();
    let top = root.join("issue_links.rs");
    found.insert(
        "issue_links.rs".to_string(),
        fs::read_to_string(&top).unwrap_or_else(|e| panic!("{}: {e}", top.display())),
    );
    collect(&root, &root.join("issue_links"), &mut found);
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

/// The function `name`, wherever in the area it is defined.
fn body_of(name: &str) -> String {
    let needle = format!("fn {name}(");
    let (file, source) = sources()
        .into_iter()
        .find(|(_, source)| source.contains(&needle))
        .unwrap_or_else(|| panic!("no fn {name} in issue_links"));
    function(&file, &source, name).join("\n")
}

/// The code lines (comments left out) of the area that contain `needle`.
fn lines_with(needle: &str) -> Vec<String> {
    let mut hits = Vec::new();
    for (file, source) in sources() {
        for (index, line) in source.lines().enumerate() {
            if !is_comment(line) && line.contains(needle) {
                hits.push(format!("{file}:{}: {}", index + 1, line.trim()));
            }
        }
    }
    hits
}

#[test]
fn no_statement_stays_on_sqlx() {
    let left = lines_with("sqlx::query");
    assert!(
        left.is_empty(),
        "the sqlx::query statements left: {left:#?}"
    );
}

#[test]
fn sqlx_helpers_are_gone_from_the_area() {
    let mut strays = Vec::new();
    for name in [
        "AssertSqlSafe",
        "QueryBuilder",
        "sqlx::FromRow",
        "fetch_one",
        "fetch_optional",
        "fetch_all",
        ".pool",
    ] {
        strays.extend(lines_with(name));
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
fn the_area_opens_its_transactions_on_sea_orm() {
    let unlink = body_of("unlink");
    assert!(
        unlink.contains("orm.begin()"),
        "unlink opens a plain transaction on SeaORM:\n{unlink}"
    );
    for name in ["place_under", "place_after", "set_order"] {
        let body = body_of(name);
        assert!(
            body.contains("begin_with_options") && body.contains("Immediate"),
            "{name} opens an immediate transaction on SeaORM:\n{body}"
        );
    }
    for stray in ["pool.begin()", "pool.acquire()", "BEGIN IMMEDIATE"] {
        let left = lines_with(stray);
        assert!(left.is_empty(), "sqlx transactions left: {left:#?}");
    }
}

#[test]
fn the_after_walk_is_one_recursive_query_in_reach_rs() {
    let source = sources()
        .remove("issue_links/reach.rs")
        .expect("missing: issue_links/reach.rs");
    assert!(
        source.contains("recursive(true)") || source.contains("// Raw:"),
        "reach.rs builds the walk as a recursive WithClause"
    );
}

#[test]
fn the_queue_reads_the_family_rule_from_issue_links() {
    let left = lines_with("FAMILY_UNDERWAY");
    assert!(
        left.is_empty(),
        "the issue_links service no longer holds or re-exports the SQL text: {left:#?}"
    );
    for file in ["runs/queue.rs", "runs/queued_tasks.rs"] {
        let path = services().join(file);
        let source =
            fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert!(
            !source.contains("FAMILY_UNDERWAY"),
            "{file} holds no FAMILY_UNDERWAY text"
        );
    }
    let path = services().join("runs/queued_tasks.rs");
    let tasks = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    assert!(
        tasks.contains("underway_of"),
        "runs/queued_tasks.rs reads the family rule through underway_of"
    );
}

#[test]
fn a_task_row_is_converted_beside_the_issues_service() {
    assert!(
        services().join("issues/rows.rs").is_file(),
        "missing: issues/rows.rs"
    );
}

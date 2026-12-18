//! Lumi's messages, task and split proposals, decisions and the MCP call log
//! are written with SeaORM. Two statements stay on sqlx:
//! `LumiMessageService::reply_in` and `report_in`, which join the
//! transaction that finishes a runner job, each with a `// sqlx:` line
//! saying so. Nothing in the area runs raw.
//!
//! The sources are read when the test runs, not compiled in, so files the
//! move adds (`rows.rs`) are found without naming them first.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// The services of the area, each a `<name>.rs` with an optional folder.
const AREA: [&str; 5] = [
    "lumi_messages",
    "task_proposals",
    "split_proposals",
    "decisions",
    "mcp_calls",
];

fn services() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src/services")
}

/// Every source file of the area, tests left out, keyed by its path under
/// `services/`.
fn sources() -> BTreeMap<String, String> {
    let root = services();
    let mut found = BTreeMap::new();
    for service in AREA {
        let top = root.join(format!("{service}.rs"));
        found.insert(
            format!("{service}.rs"),
            fs::read_to_string(&top).unwrap_or_else(|e| panic!("{}: {e}", top.display())),
        );
        collect(&root, &root.join(service), &mut found);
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

/// Every non-comment line of the area holding one of `needles`, by file and
/// function.
fn hits(needles: &[&str]) -> BTreeMap<(String, String), usize> {
    let mut found = BTreeMap::new();
    for (file, source) in sources() {
        let lines: Vec<&str> = source.lines().collect();
        for (index, line) in lines.iter().enumerate() {
            if !is_comment(line) && needles.iter().any(|needle| line.contains(needle)) {
                *found
                    .entry((file.clone(), enclosing(&lines, index)))
                    .or_default() += 1;
            }
        }
    }
    found
}

#[test]
fn only_reply_in_and_report_in_stay_on_sqlx() {
    let wanted = BTreeMap::from([
        (("lumi_messages.rs".to_string(), "reply_in".to_string()), 1),
        (("lumi_messages.rs".to_string(), "report_in".to_string()), 1),
    ]);
    assert_eq!(
        hits(&["sqlx::query"]),
        wanted,
        "the sqlx::query statements left"
    );
}

#[test]
fn reply_in_and_report_in_say_why_they_stay_on_sqlx() {
    let source = sources().remove("lumi_messages.rs").unwrap();
    let lines: Vec<&str> = source.lines().collect();
    for name in ["reply_in", "report_in"] {
        let signature = lines
            .iter()
            .position(|line| line.contains(&format!("fn {name}(")))
            .unwrap_or_else(|| panic!("lumi_messages.rs has {name}"));
        let reasons = above(&lines, signature)
            .into_iter()
            .filter(|line| line.starts_with("// sqlx:"))
            .count();
        assert_eq!(
            reasons,
            1,
            "one `// sqlx:` line sits above {name}: {:#?}",
            above(&lines, signature)
        );
    }
}

#[test]
fn sqlx_helpers_are_left_only_where_the_two_inserts_need_them() {
    let mut strays = Vec::new();
    for (file, source) in sources() {
        for (index, line) in source.lines().enumerate() {
            if is_comment(line) {
                continue;
            }
            for name in [
                "AssertSqlSafe",
                "QueryBuilder",
                "FromRow",
                "#[sqlx(",
                "SqliteConnection",
            ] {
                let allowed = name == "SqliteConnection" && file == "lumi_messages.rs";
                if line.contains(name) && !allowed {
                    strays.push(format!("{file}:{}: {}", index + 1, line.trim()));
                }
            }
        }
    }
    assert!(strays.is_empty(), "sqlx helpers still used: {strays:#?}");
}

#[test]
fn nothing_in_the_area_runs_raw() {
    let raw = hits(&[
        "execute_raw",
        "query_one_raw",
        "query_all_raw",
        "execute_unprepared",
        "from_sql_and_values",
    ]);
    assert!(raw.is_empty(), "raw SeaORM calls: {raw:#?}");
}

#[test]
fn the_row_conversions_sit_beside_each_service() {
    let missing: Vec<String> = AREA
        .iter()
        .map(|service| format!("{service}/rows.rs"))
        .filter(|rows| !services().join(rows).is_file())
        .collect();
    assert!(missing.is_empty(), "missing: {missing:?}");
}

#[test]
fn the_decision_rules_at_the_crate_root_hold_no_query() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/decisions.rs");
    let source = fs::read_to_string(&path).unwrap();
    let before_tests: Vec<(usize, &str)> = source
        .lines()
        .enumerate()
        .take_while(|(_, line)| !line.contains("mod tests"))
        .filter(|(_, line)| !is_comment(line) && line.contains("sqlx"))
        .collect();
    assert!(
        before_tests.is_empty(),
        "decisions.rs uses sqlx outside its tests: {before_tests:?}"
    );
}

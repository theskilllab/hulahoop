//! The artifacts, memories and reviews services are written with SeaORM.
//! Five statements stay on sqlx, each with a `// sqlx:` line saying why:
//! the full-text reads (`matching_ids`, `matching_rows`, both statements of
//! `shared_matching`) and `forget_repository_in`, which joins a transaction
//! opened on sqlx elsewhere.
//!
//! The sources are read when the test runs, not compiled in, so files the
//! move adds (`rows.rs`, `search.rs`) are found without naming them first.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// The statements allowed to stay on sqlx: file, function, how many.
const STAYING: [(&str, &str, usize); 4] = [
    ("memories/search.rs", "matching_ids", 1),
    ("memories/index.rs", "matching_rows", 1),
    ("memories/lumi.rs", "shared_matching", 2),
    ("memories/repository.rs", "forget_repository_in", 1),
];

fn services() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src/services")
}

/// Every source file of the three services, tests left out, keyed by its
/// path under `services/`.
fn sources() -> BTreeMap<String, String> {
    let root = services();
    let mut found = BTreeMap::new();
    for top in ["artifacts", "memories", "reviews"] {
        let file = root.join(format!("{top}.rs"));
        found.insert(
            format!("{top}.rs"),
            fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display())),
        );
        collect(&root, &root.join(top), &mut found);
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

/// The `// sqlx:` lines in the comments and attributes right above a
/// function: a reason may sit there as well as inside it.
fn reasons_above(lines: &[&str], signature: usize) -> usize {
    lines[..signature]
        .iter()
        .rev()
        .take_while(|line| is_comment(line) || line.trim_start().starts_with("#["))
        .filter(|line| line.trim_start().starts_with("// sqlx:"))
        .count()
}

#[test]
fn only_the_five_full_text_and_joined_statements_stay_on_sqlx() {
    let mut hits: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut unexplained = Vec::new();
    for (file, source) in sources() {
        let lines: Vec<&str> = source.lines().collect();
        let mut since_last = 0;
        for (index, line) in lines.iter().enumerate() {
            if is_comment(line) {
                if line.trim_start().starts_with("// sqlx:") {
                    since_last += 1;
                }
                continue;
            }
            if line.trim_start().starts_with("fn ") || line.contains(" fn ") {
                since_last = reasons_above(&lines, index);
            }
            if !line.contains("sqlx::query") {
                continue;
            }
            let function = enclosing(&lines, index);
            if since_last == 0 {
                unexplained.push(format!("{file}:{} in {function}", index + 1));
            }
            since_last = 0;
            *hits.entry((file.clone(), function)).or_default() += 1;
        }
    }
    let wanted: BTreeMap<(String, String), usize> = STAYING
        .iter()
        .map(|(file, function, count)| ((file.to_string(), function.to_string()), *count))
        .collect();
    assert_eq!(hits, wanted, "the sqlx::query statements left");
    assert!(
        unexplained.is_empty(),
        "each statement left on sqlx has a `// sqlx:` line before it: {unexplained:#?}"
    );
}

#[test]
fn sqlx_helpers_are_imported_only_where_a_statement_left_needs_them() {
    // shared_matching builds its SQL from constants; forget_repository_in
    // takes the caller's sqlx connection. Nothing else needs either, and the
    // batch builder goes with record_use's move.
    let allowed: [(&str, &str); 2] = [
        ("AssertSqlSafe", "memories/lumi.rs"),
        ("SqliteConnection", "memories/repository.rs"),
    ];
    let mut strays = Vec::new();
    for (file, source) in sources() {
        for (index, line) in source.lines().enumerate() {
            if is_comment(line) {
                continue;
            }
            for name in ["AssertSqlSafe", "SqliteConnection", "QueryBuilder"] {
                if line.contains(name) && !allowed.contains(&(name, file.as_str())) {
                    strays.push(format!("{file}:{}: {}", index + 1, line.trim()));
                }
            }
        }
    }
    assert!(strays.is_empty(), "sqlx helpers still used: {strays:#?}");
}

#[test]
fn the_row_conversions_sit_beside_each_service() {
    let root = services();
    let missing: Vec<&str> = [
        "artifacts/rows.rs",
        "reviews/rows.rs",
        "memories/rows.rs",
        "memories/search.rs",
    ]
    .into_iter()
    .filter(|file| !root.join(file).is_file())
    .collect();
    assert!(missing.is_empty(), "missing: {missing:?}");
}

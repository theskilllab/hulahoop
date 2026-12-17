//! The people-and-access services are written with SeaORM. sqlx stays only
//! where a caller's sqlx transaction is joined, and every statement SeaORM
//! cannot type runs through its raw interface with a reason beside it.

const SERVICES: [(&str, &str); 8] = [
    ("users.rs", include_str!("../users.rs")),
    ("sessions.rs", include_str!("../sessions.rs")),
    ("members.rs", include_str!("../members.rs")),
    ("invites.rs", include_str!("../invites.rs")),
    ("api_tokens.rs", include_str!("../api_tokens.rs")),
    ("personal_tokens.rs", include_str!("../personal_tokens.rs")),
    ("workspaces.rs", include_str!("../workspaces.rs")),
    ("settings.rs", include_str!("../settings.rs")),
];

/// The lines that are code, with their line number: comments say why sqlx
/// stays and may name it.
fn code_lines(source: &str) -> Vec<(usize, &str)> {
    source
        .lines()
        .enumerate()
        .map(|(index, line)| (index + 1, line))
        .filter(|(_, line)| !line.trim_start().starts_with("//"))
        .collect()
}

/// The lines of the method `name`, from its signature to the closing brace
/// at the method's own indentation.
fn method<'s>(source: &'s str, name: &str) -> Vec<&'s str> {
    let signature = format!("fn {name}");
    let lines: Vec<&str> = source.lines().collect();
    let start = lines
        .iter()
        .position(|line| line.contains(&signature))
        .unwrap_or_else(|| panic!("workspaces.rs has no {name}"));
    let end = lines[start..]
        .iter()
        .position(|line| *line == "    }")
        .map(|offset| start + offset)
        .unwrap_or_else(|| panic!("{name} never closes"));
    lines[start..=end].to_vec()
}

/// The comment lines directly above the method `name`.
fn comment_above<'s>(source: &'s str, name: &str) -> Vec<&'s str> {
    let signature = format!("fn {name}");
    let lines: Vec<&str> = source.lines().collect();
    let start = lines
        .iter()
        .position(|line| line.contains(&signature))
        .unwrap_or_else(|| panic!("workspaces.rs has no {name}"));
    lines[..start]
        .iter()
        .rev()
        .take_while(|line| {
            let line = line.trim_start();
            line.starts_with("//") || line.starts_with("#[")
        })
        .copied()
        .collect()
}

#[test]
fn no_sqlx_query_is_left_in_the_people_and_access_services() {
    let mut left = Vec::new();
    for (file, source) in SERVICES {
        let kept = if file == "workspaces.rs" {
            method(source, "ids_in")
        } else {
            Vec::new()
        };
        for (number, line) in code_lines(source) {
            let imports_sqlx = line.trim_start().starts_with("use sqlx");
            // `ids_in` needs `SqliteConnection`; nothing else imports from sqlx.
            let stray_import = imports_sqlx && (file != "workspaces.rs" || line.contains("query"));
            let queries = line.contains("sqlx::query");
            if (queries && !kept.contains(&line)) || stray_import {
                left.push(format!("{file}:{number}: {}", line.trim()));
            }
        }
    }
    assert!(
        left.is_empty(),
        "these lines still query through sqlx:\n{}",
        left.join("\n")
    );
}

#[test]
fn workspace_ids_stay_on_sqlx_and_say_why() {
    let source = SERVICES[6].1;
    let body = method(source, "ids_in");
    assert!(
        body[0].contains("&mut SqliteConnection"),
        "ids_in still joins the connectors' sqlx transaction: {}",
        body[0]
    );
    let comment = comment_above(source, "ids_in").join("\n");
    assert!(
        comment.contains("Stays on sqlx") && comment.contains("sub-task 5"),
        "ids_in names why it stays on sqlx and when it moves:\n{comment}"
    );
}

#[test]
fn the_schema_probes_run_raw_through_sea_orm_with_their_reason() {
    let body = method(SERVICES[6].1, "lumi_harnesses_in_use");
    assert!(
        !body.iter().any(|line| line.contains("sqlx::")),
        "lumi_harnesses_in_use no longer uses sqlx"
    );
    let raw_calls = body
        .iter()
        .filter(|line| line.contains("query_one_raw"))
        .count();
    let reasons = body
        .iter()
        .filter(|line| line.trim_start().starts_with("// Raw:"))
        .count();
    assert_eq!(raw_calls, 2, "sqlite_master and pragma_table_info run raw");
    assert_eq!(reasons, 2, "each raw statement has its `// Raw:` line");
}

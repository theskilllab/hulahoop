//! The people-and-access services are written with SeaORM, and every
//! statement SeaORM cannot type runs through its raw interface with a reason
//! beside it.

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

/// The lines that are code, with their line number: a comment may name sqlx.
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

#[test]
fn no_sqlx_query_is_left_in_the_people_and_access_services() {
    let mut left = Vec::new();
    for (file, source) in SERVICES {
        for (number, line) in code_lines(source) {
            let imports_sqlx = line.trim_start().starts_with("use sqlx");
            if imports_sqlx || line.contains("sqlx::query") {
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
fn workspace_ids_join_a_seaorm_transaction() {
    let body = method(SERVICES[6].1, "ids_in");
    assert!(
        body[0].contains("ConnectionTrait"),
        "ids_in joins the connectors' SeaORM transaction: {}",
        body[0]
    );
    let strays: Vec<&str> = body
        .iter()
        .filter(|line| line.contains("sqlx::"))
        .copied()
        .collect();
    assert!(strays.is_empty(), "ids_in no longer uses sqlx: {strays:?}");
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

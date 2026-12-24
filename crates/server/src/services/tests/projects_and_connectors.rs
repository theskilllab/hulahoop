//! The projects, milestones, workflows and connectors services are written
//! with SeaORM and hold no sqlx at all. The two transactions they join are
//! opened on SeaORM, and the plan fee written inside one of them goes through
//! the cost plans entity, not a raw statement.

const SERVICES: [(&str, &str); 4] = [
    ("projects.rs", include_str!("../projects.rs")),
    ("milestones.rs", include_str!("../milestones.rs")),
    ("workflows.rs", include_str!("../workflows.rs")),
    ("connectors.rs", include_str!("../connectors.rs")),
];

const COSTS: &str = include_str!("../costs.rs");
const ENGINE_CONNECTORS: &str = include_str!("../../engine/connectors.rs");
const GQL: &str = include_str!("../../gql/mutation/projects.rs");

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

#[test]
fn the_four_services_hold_no_sqlx() {
    let mut left = Vec::new();
    for (file, source) in SERVICES {
        for (index, line) in source.lines().enumerate() {
            if !is_comment(line) && line.contains("sqlx") {
                left.push(format!("{file}:{}: {}", index + 1, line.trim()));
            }
        }
    }
    assert!(
        left.is_empty(),
        "these lines still use sqlx:\n{}",
        left.join("\n")
    );
}

#[test]
fn the_plan_fee_is_typed() {
    let body = function("costs.rs", COSTS, "save_plan_fee_in");
    let signature = body[..body.iter().position(|l| l.contains('{')).unwrap_or(0) + 1].join(" ");
    assert!(
        signature.contains("ConnectionTrait"),
        "save_plan_fee_in takes a SeaORM connection: {signature}"
    );
    let strays: Vec<&str> = body
        .iter()
        .filter(|line| !is_comment(line))
        .filter(|line| {
            ["sqlx", "execute_raw", "Statement::from_sql_and_values"]
                .iter()
                .any(|needle| line.contains(needle))
        })
        .copied()
        .collect();
    assert!(
        strays.is_empty(),
        "save_plan_fee_in writes through the entity, not a raw statement: {strays:?}"
    );
}

fn opens_on_sea_orm(file: &str, source: &str, name: &str) {
    let body = function(file, source, name).join("\n");
    assert!(
        body.contains("orm.begin()"),
        "{name} opens its transaction on SeaORM:\n{body}"
    );
    assert!(
        !body.contains("pool.begin()"),
        "{name} no longer opens a sqlx transaction"
    );
}

#[test]
fn choosing_a_connector_plan_opens_a_sea_orm_transaction() {
    opens_on_sea_orm(
        "engine/connectors.rs",
        ENGINE_CONNECTORS,
        "set_connector_plan",
    );
}

#[test]
fn creating_a_project_opens_a_sea_orm_transaction() {
    opens_on_sea_orm("gql/mutation/projects.rs", GQL, "create_project");
}

//! An agent learns from every prompt that a turn starts light and asks for
//! build room before anything heavy; the starter house rules say so where
//! they tell it to run the suite.

use super::{CONTRACT, HOUSE_RULES};

const MCP: &str = include_str!("../../../../../docs/MCP.md");
const DATA_MODEL: &str = include_str!("../../../../../docs/DATA-MODEL.md");

#[test]
fn the_run_contract_has_a_build_room_section_naming_the_tool() {
    let start = CONTRACT
        .find("## Build room")
        .expect("a Build room section");
    let section = &CONTRACT[start + 2..];
    let section = &section[..section.find("\n## ").unwrap_or(section.len())];
    assert!(
        section.contains("`ask_for_build_room`"),
        "the section does not name the tool: {section}"
    );
    assert!(section.contains("`granted`"), "{section}");
    assert!(section.contains("`waiting`"), "{section}");
}

#[test]
fn the_starter_house_rules_ask_for_room_before_the_suite() {
    let bullet = HOUSE_RULES
        .lines()
        .find(|line| line.contains("ask_for_build_room"))
        .expect("the starter house rules name ask_for_build_room");
    assert!(bullet.contains("granted"), "{bullet}");
}

#[test]
fn the_docs_describe_build_room() {
    assert!(
        MCP.contains("### ask_for_build_room"),
        "docs/MCP.md has no section"
    );
    for column in [
        "allowance_bytes",
        "room_asked_at",
        "room_granted_at",
        "room_memory_bytes",
    ] {
        assert!(
            DATA_MODEL.contains(column),
            "docs/DATA-MODEL.md lacks {column}"
        );
    }
}

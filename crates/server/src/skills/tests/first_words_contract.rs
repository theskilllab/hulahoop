//! A turn a person's comment started opens with one or two sentences, shown
//! on the task as its reply: the run contract says so and names the input
//! field, and the docs describe the columns and the tool's field.

use super::CONTRACT;

const MCP: &str = include_str!("../../../../../docs/MCP.md");
const DATA_MODEL: &str = include_str!("../../../../../docs/DATA-MODEL.md");

#[test]
fn the_run_contract_states_the_opening_rule() {
    let paragraph = CONTRACT
        .split("\n- ")
        .find(|item| item.contains("`started_by`"))
        .expect("the contract names `started_by`");
    assert!(paragraph.contains("one or two sentences"), "{paragraph}");
    assert!(paragraph.contains("before any tool call"), "{paragraph}");
    assert!(paragraph.contains("reply"), "{paragraph}");
}

#[test]
fn the_docs_describe_the_reply() {
    for column in ["reply_to_comment_id", "replies_to_comment_id"] {
        assert!(
            DATA_MODEL.contains(column),
            "docs/DATA-MODEL.md lacks {column}"
        );
    }
    assert!(MCP.contains("replies_to"), "docs/MCP.md lacks replies_to");
}

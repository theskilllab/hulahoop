//! An agent learns from every prompt that it can return a task to an earlier
//! agent of its status, what it is handed when a task comes back to it, and
//! that a decision only a person can make is still a question.

use super::CONTRACT;

const MCP: &str = include_str!("../../../../../docs/MCP.md");
const WORKFLOW: &str = include_str!("../../../../../docs/WORKFLOW.md");
const DATA_MODEL: &str = include_str!("../../../../../docs/DATA-MODEL.md");

#[test]
fn the_run_contract_says_when_to_return_a_task_and_when_to_ask() {
    assert!(
        CONTRACT.contains("`return_task`"),
        "the contract does not name return_task"
    );
    assert!(
        CONTRACT.contains("`returned`"),
        "the contract does not describe the returned input"
    );
    assert!(
        CONTRACT.contains("Among the three"),
        "the contract still counts two ways a turn ends"
    );
    assert!(!CONTRACT.contains("Between the two"));
    let ending = &CONTRACT[CONTRACT.find("## How a turn ends").expect("the section")..];
    let bullet = ending
        .lines()
        .find(|line| line.starts_with("- `return_task`"))
        .expect("a bullet for return_task under How a turn ends");
    let paragraph = &ending[ending.find(bullet).unwrap()..];
    let paragraph = &paragraph[..paragraph.find("\n\n").unwrap_or(paragraph.len())];
    assert!(
        paragraph.contains("ask_question"),
        "the bullet does not say a person's decision is still ask_question: {paragraph}"
    );
}

#[test]
fn the_docs_describe_returning_a_task() {
    assert!(
        MCP.contains("### return_task"),
        "docs/MCP.md has no section"
    );
    assert!(
        MCP.contains("`returned`"),
        "docs/MCP.md does not hand it over"
    );
    assert!(
        WORKFLOW.contains("return_task"),
        "docs/WORKFLOW.md does not say a status's team can return a task"
    );
    for column in ["return_to", "return_reason", "turn_returns"] {
        assert!(
            DATA_MODEL.contains(column),
            "docs/DATA-MODEL.md lacks {column}"
        );
    }
}

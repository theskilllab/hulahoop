//! The first turn is read from the document in order: the first status that
//! names an agent, and on its `Users:` line the first token that is not a
//! person or nobody.

use crate::workflow::{parse, FirstTurn, Workflow};
use crate::IssueStatus;

/// A document of `(heading, users line)` sections, in that order.
fn document(sections: &[(&str, &str)]) -> Workflow {
    let mut source = String::from("# Workflows\n");
    for (heading, users) in sections {
        source.push_str(&format!("\n## {heading}\n\nUsers: {users}\n"));
    }
    parse(&source)
}

/// The first turn and the status of its section.
fn first(workflow: &Workflow) -> Option<(IssueStatus, FirstTurn)> {
    workflow
        .first_turn()
        .map(|(section, turn)| (section.status, turn.clone()))
}

#[test]
fn the_first_agent_of_the_first_status_that_names_one_has_the_first_turn() {
    let workflow = document(&[
        ("Backlog", "human"),
        ("To do", "@Architect, Developer"),
        ("In progress", "@Developer"),
    ]);
    assert_eq!(
        first(&workflow),
        Some((IssueStatus::Todo, FirstTurn::Agent("Architect".into())))
    );
    let (section, _) = workflow.first_turn().unwrap();
    assert_eq!(section.title, "To do");
}

#[test]
fn a_person_before_any_on_the_line_leaves_the_turn_to_any() {
    let workflow = document(&[("To do", "human, any"), ("In progress", "@Developer")]);
    assert_eq!(first(&workflow), Some((IssueStatus::Todo, FirstTurn::Any)));
}

/// `names_in` drops a bare `any`, so the line's own order is what tells.
#[test]
fn a_bare_any_is_the_first_turn() {
    let workflow = document(&[("To do", "any"), ("In progress", "@Developer")]);
    assert_eq!(first(&workflow), Some((IssueStatus::Todo, FirstTurn::Any)));
}

#[test]
fn any_idle_agent_is_any() {
    let workflow = document(&[("To do", "any idle agent"), ("In progress", "@Developer")]);
    assert_eq!(first(&workflow), Some((IssueStatus::Todo, FirstTurn::Any)));
}

#[test]
fn any_after_a_name_does_not_take_the_turn_from_it() {
    let workflow = document(&[("To do", "@Developer, any")]);
    assert_eq!(
        first(&workflow),
        Some((IssueStatus::Todo, FirstTurn::Agent("Developer".into())))
    );
}

#[test]
fn a_reason_after_the_name_is_cut() {
    let workflow = document(&[("To do", "Developer - when ready")]);
    assert_eq!(
        first(&workflow),
        Some((IssueStatus::Todo, FirstTurn::Agent("Developer".into())))
    );
}

#[test]
fn nobody_words_are_skipped() {
    let workflow = document(&[("Backlog", "none"), ("To do", "nobody, @Developer")]);
    assert_eq!(
        first(&workflow),
        Some((IssueStatus::Todo, FirstTurn::Agent("Developer".into())))
    );
}

/// Blocked and Done start nothing, whatever they name.
#[test]
fn agents_named_only_in_blocked_or_done_give_no_first_turn() {
    let workflow = document(&[
        ("Backlog", "human"),
        ("Blocked", "@Helper"),
        ("Done", "@Closer"),
    ]);
    assert_eq!(first(&workflow), None);
}

#[test]
fn a_document_of_people_only_gives_no_first_turn() {
    let workflow = document(&[
        ("Backlog", "human"),
        ("To do", "you, me"),
        ("In progress", "person"),
    ]);
    assert_eq!(first(&workflow), None);
}

#[test]
fn named_agents_lists_every_sections_names_in_order() {
    let workflow = document(&[
        ("Backlog", "human"),
        ("To do", "any"),
        ("In progress", "@Developer, @Reviewer"),
        ("In review", "Reviewer - when the pull request is open"),
        ("Blocked", "@Helper"),
        ("Done", "human"),
    ]);
    let names = workflow.named_agents();
    for name in ["Developer", "Reviewer", "Helper"] {
        assert!(names.contains(&name), "{name} in {names:?}");
    }
    let at = |name: &str| names.iter().position(|n| *n == name).unwrap();
    assert!(at("Developer") < at("Reviewer"));
    assert!(at("Reviewer") < at("Helper"));
    assert!(!names.iter().any(|n| n.eq_ignore_ascii_case("human")));
    assert!(!names.iter().any(|n| n.eq_ignore_ascii_case("any")));
}

#[test]
fn a_document_naming_no_agent_names_none() {
    let workflow = document(&[("Backlog", "human"), ("To do", "any")]);
    assert!(workflow.named_agents().is_empty());
}

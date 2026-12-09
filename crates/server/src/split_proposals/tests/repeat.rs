use super::super::answer::command;
use super::super::repeat::{same_split, same_sub_tasks};
use super::*;

fn entry(title: &str, plan: &str, after: Vec<After>) -> Entry {
    Entry {
        title: title.into(),
        plan: plan.into(),
        repo_id: None,
        after,
        task_id: None,
    }
}

#[test]
fn the_two_tool_names_are_commands_and_nothing_else_is() {
    assert_eq!(command("accept_split"), Some(SplitAnswer::Accepted));
    assert_eq!(command(" `Accept_Split` "), Some(SplitAnswer::Accepted));
    assert_eq!(command("\"reject_split\""), Some(SplitAnswer::Rejected));
    assert_eq!(command("yes"), None);
    assert_eq!(command("accept_split please"), None);
    assert_eq!(command("accept"), None);
}

#[test]
fn a_split_is_the_same_whatever_its_case_and_spacing() {
    let first = vec![
        entry("Add the column", "## Column\n\nAdd it.", vec![]),
        entry(
            "Document it",
            "Say so.",
            vec![After::Position { position: 1 }],
        ),
    ];
    let again = vec![
        entry("add  the Column", "## Column\nAdd   it.", vec![]),
        entry(
            "Document it ",
            "Say so.",
            vec![After::Position { position: 1 }],
        ),
    ];
    assert!(same_sub_tasks(&first, &again));
    assert!(same_split(&first, &again));
}

#[test]
fn a_changed_plan_order_or_link_is_another_split() {
    let first = vec![
        entry("Add the column", "Add it.", vec![]),
        entry("Document it", "Say so.", vec![]),
    ];
    let new_plan = vec![
        entry("Add the column", "Add it, nullable.", vec![]),
        entry("Document it", "Say so.", vec![]),
    ];
    assert!(same_sub_tasks(&first, &new_plan));
    assert!(!same_split(&first, &new_plan));
    let swapped = vec![first[1].clone(), first[0].clone()];
    assert!(!same_sub_tasks(&first, &swapped));
    let linked = vec![
        first[0].clone(),
        entry(
            "Document it",
            "Say so.",
            vec![After::Position { position: 1 }],
        ),
    ];
    assert!(!same_sub_tasks(&first, &linked));
    assert!(!same_sub_tasks(&first, &first[..1]));
}

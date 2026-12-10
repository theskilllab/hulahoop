//! `effects.rs` declares, once, what each person tool does: it reads, or it
//! changes something and says how in a sentence. Lumi is offered only the
//! tools that read, so a tool missing here would be mistaken for neither.

use crate::mcp::effects::{self, Change, Effect, Undo};
use crate::mcp::tools::{self, Kind};

/// The person tools that only read (the parent plan's D4).
const READS: [&str; 15] = [
    "list_agents",
    "list_milestones",
    "list_notes",
    "list_projects",
    "list_proposals",
    "list_runs",
    "list_tasks",
    "read_checklist",
    "read_comments",
    "read_costs",
    "read_effort",
    "read_run",
    "read_split",
    "read_task",
    "updates",
];

/// What an unlisted tool is taken to do: never a read.
const FALLBACK_VERB: &str = "made a change to";

/// Each changing tool's verb, rest and whether it can be undone (the plan's
/// table P4, placeholders named as the tool's own required arguments).
const CHANGES: [(&str, &str, &str, bool); 24] = [
    ("create_task", "created", "", true),
    ("comment", "commented on", "", true),
    ("answer_question", "answered the question on", "", false),
    ("archive_note", "archived a note", "", true),
    ("move_task", "moved", " to {status}", true),
    ("cancel_run", "cancelled the run on", "", false),
    ("retry_run", "started", "", false),
    (
        "set_priority",
        "changed the priority of",
        " to {priority}",
        true,
    ),
    ("accept_proposal", "accepted a proposed task", "", false),
    ("dismiss_proposal", "dismissed a proposed task", "", false),
    ("update_task", "edited", "", true),
    ("set_milestone", "set the milestone of", "", true),
    ("set_assignee", "changed who works on", "", true),
    ("abandon_task", "abandoned", "", false),
    ("create_sub_task", "created a sub-task of", "", true),
    ("link_sub_task", "made a sub-task of {task} from", "", true),
    ("detach_sub_task", "detached", " from its parent", true),
    ("reorder_sub_tasks", "reordered the sub-tasks of", "", true),
    ("add_after", "queued", " after {after}", true),
    ("remove_after", "stopped", " waiting for {after}", true),
    ("accept_split", "accepted the split of", "", false),
    ("reject_split", "rejected the split of", "", false),
    ("plan_again", "sent back to planning", "", false),
    ("pass_turn", "passed the stopped turn on", "", false),
];

fn person_tools() -> Vec<String> {
    tools::listed(Kind::Person, false)
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_string())
        .collect()
}

fn change(tool: &str) -> Change {
    match effects::effect(tool) {
        Effect::Changes(change) => change,
        Effect::Reads => panic!("{tool} is declared as a read"),
    }
}

#[test]
fn every_person_tool_declares_its_effect() {
    let listed = person_tools();
    assert_eq!(listed.len(), READS.len() + CHANGES.len(), "{listed:?}");
    for tool in &listed {
        assert!(effects::declared(tool), "{tool} has no entry in effects.rs");
        let reads = READS.contains(&tool.as_str());
        match effects::effect(tool) {
            Effect::Reads => assert!(reads, "{tool} is not a reading tool"),
            Effect::Changes(change) => {
                assert!(!reads, "{tool} only reads");
                assert_ne!(change.verb, FALLBACK_VERB, "{tool} falls back");
            }
        }
    }
    // No entry names a tool the server does not serve.
    for (tool, ..) in CHANGES {
        assert!(
            listed.iter().any(|name| name == tool),
            "{tool} is not a person tool"
        );
    }
    for tool in READS {
        assert!(
            listed.iter().any(|name| name == tool),
            "{tool} is not a person tool"
        );
    }
}

#[test]
fn each_changing_tool_says_what_it_did() {
    for (tool, verb, rest, undoable) in CHANGES {
        let change = change(tool);
        assert_eq!((change.verb, change.rest), (verb, rest), "{tool}");
        assert_eq!(matches!(change.undo, Undo::WhenOffered), undoable, "{tool}");
        assert!(!change.asked_only, "{tool}");
        let group = if tool == "create_sub_task" {
            Some("New sub-tasks")
        } else {
            None
        };
        assert_eq!(change.group, group, "{tool}");
    }
}

#[test]
fn an_unlisted_tool_is_a_change_never_a_read() {
    assert!(!effects::declared("no_such_tool"));
    let change = change("no_such_tool");
    assert_eq!(
        (change.verb, change.rest, change.group),
        (FALLBACK_VERB, "", None)
    );
    assert!(matches!(change.undo, Undo::WhenOffered));
    assert!(!change.asked_only);
}

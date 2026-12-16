//! `effects.rs` declares, once, what each person tool does: it reads, or it
//! changes something and says how in a sentence. Lumi's action list is told
//! from these entries, and an asked-only change is refused to Lumi outside a
//! conversation (D8).

use crate::mcp::effects::{self, Change, Effect, Undo, ASKED_ONLY};
use crate::mcp::lumi_caller::{LumiAsk, Origin};
use crate::mcp::tools::{self, Kind};
use uuid::Uuid;

/// The person tools Lumi uses only when a person asks in the conversation.
const ASKED_ONLY_TOOLS: [&str; 16] = [
    "mark_task",
    "rerun_failed_checks",
    "update_branch",
    "create_routine",
    "update_routine",
    "stop_routine",
    "start_routine",
    "delete_routine",
    "run_routine",
    "set_time_zone",
    "save_note",
    "forget_note",
    "draft_release",
    "update_release",
    "delete_release",
    "write_release_notes",
];

/// The person tools that only read (the parent plan's D4).
const READS: [&str; 23] = [
    "list_agents",
    "list_artifacts",
    "list_milestones",
    "list_notes",
    "list_projects",
    "list_proposals",
    "list_releases",
    "list_routines",
    "list_runs",
    "list_tasks",
    "preview_release",
    "read_agent_activity",
    "read_artifact",
    "read_checklist",
    "read_comments",
    "read_costs",
    "read_effort",
    "read_release",
    "read_routine",
    "read_run",
    "read_split",
    "read_task",
    "updates",
];

/// What an unlisted tool is taken to do: never a read.
const FALLBACK_VERB: &str = "made a change to";

/// Each changing tool's verb, rest and whether it can be undone (the plan's
/// table P4, placeholders named as the tool's own required arguments).
const CHANGES: [(&str, &str, &str, bool); 43] = [
    ("create_task", "created", "", true),
    ("comment", "commented on", "", true),
    ("comment_and_resume", "commented on and resumed", "", false),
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
    ("link_sub_task", "gave", " the sub-task {sub_task}", true),
    ("detach_sub_task", "detached", " from its parent", true),
    ("reorder_sub_tasks", "reordered the sub-tasks of", "", true),
    ("add_after", "queued", " after {after}", true),
    ("remove_after", "stopped", " waiting for {after}", true),
    ("accept_split", "accepted the split of", "", false),
    ("reject_split", "rejected the split of", "", false),
    ("plan_again", "sent back to planning", "", false),
    ("pass_turn", "passed the stopped turn on", "", false),
    ("mark_task", "marked", " as {as}", true),
    ("ask_person", "asked a question on", "", false),
    ("answer_lumi", "answered Lumi's question on", "", false),
    (
        "rerun_failed_checks",
        "re-ran the failed checks of",
        "",
        false,
    ),
    (
        "update_branch",
        "updated the branch of",
        " from its base branch",
        false,
    ),
    ("create_routine", "created the routine", " {name}", true),
    ("update_routine", "changed the routine", " {routine}", true),
    ("stop_routine", "stopped the routine", " {routine}", true),
    ("start_routine", "started the routine", " {routine}", true),
    ("delete_routine", "deleted the routine", " {routine}", false),
    ("run_routine", "ran the routine", " {routine}", false),
    ("draft_release", "drafted the release", " {version}", false),
    ("update_release", "changed the release", " {release}", false),
    ("delete_release", "deleted the release", " {release}", false),
    (
        "write_release_notes",
        "asked for the notes of a release to be written",
        "",
        false,
    ),
    (
        "set_time_zone",
        "set the time zone",
        " to {time_zone}",
        true,
    ),
    ("save_note", "remembered", ": {title}", true),
    ("forget_note", "forgot a note", "", false),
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
        assert_eq!(
            change.asked_only,
            ASKED_ONLY_TOOLS.contains(&tool),
            "{tool}"
        );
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

fn ask(origin: Origin) -> LumiAsk {
    LumiAsk {
        job: Uuid::now_v7(),
        workspace: Uuid::now_v7(),
        origin,
    }
}

fn constructed(asked_only: bool) -> Effect {
    Effect::Changes(Change {
        verb: "marked ready",
        rest: "",
        group: None,
        undo: Undo::WhenOffered,
        asked_only,
    })
}

/// D8: an asked-only change is refused to Lumi when no person asked for it in
/// a conversation, and to nobody else.
#[test]
fn an_asked_only_change_is_refused_outside_a_conversation() {
    let routine = ask(Origin::Routine);
    let conversation = ask(Origin::Conversation);
    assert_eq!(
        effects::refusal(&constructed(true), Some(&routine)),
        Some(ASKED_ONLY)
    );
    assert_eq!(
        ASKED_ONLY,
        "Lumi does this only when a person asks for it in the conversation."
    );
    assert_eq!(
        effects::refusal(&constructed(true), Some(&conversation)),
        None
    );
    assert_eq!(effects::refusal(&constructed(true), None), None, "a person");
    assert_eq!(
        effects::refusal(&constructed(false), Some(&routine)),
        None,
        "not asked-only"
    );
    assert_eq!(effects::refusal(&Effect::Reads, Some(&routine)), None);
}

/// Ready marker D7, D8, the pull request actions and the routine tools:
/// `mark_task`, `rerun_failed_checks`, `update_branch` and the seven routine
/// tools that change something are the asked-only tools; every other person
/// tool is open to a routine's Lumi.
#[test]
fn only_the_asked_only_tools_are_refused_to_a_routine() {
    let routine = ask(Origin::Routine);
    let listed = person_tools();
    for asked_only in ASKED_ONLY_TOOLS {
        assert!(
            listed.iter().any(|tool| tool == asked_only),
            "{asked_only} is not listed: {listed:?}"
        );
    }
    for tool in listed {
        let refusal = ASKED_ONLY_TOOLS
            .contains(&tool.as_str())
            .then_some(ASKED_ONLY);
        assert_eq!(
            effects::refusal(&effects::effect(&tool), Some(&routine)),
            refusal,
            "{tool}"
        );
    }
}

/// P2: placeholders are only in `rest`, which is dropped whole when it
/// cannot be filled; a verb with one would show `{name}` to a person.
#[test]
fn no_verb_in_the_table_holds_a_placeholder() {
    for tool in person_tools() {
        if let Effect::Changes(change) = effects::effect(&tool) {
            assert!(!change.verb.contains('{'), "{tool}: {}", change.verb);
        }
    }
}

/// HUL-135 D4: `ask_person` exists for work nobody is watching, so a routine
/// may ask; it is declared, never undone.
#[test]
fn a_routine_may_leave_a_question_for_a_person() {
    assert!(effects::declared("ask_person"));
    let effect = effects::effect("ask_person");
    assert_eq!(effects::refusal(&effect, Some(&ask(Origin::Routine))), None);
    assert!(matches!(change("ask_person").undo, Undo::Never));
}

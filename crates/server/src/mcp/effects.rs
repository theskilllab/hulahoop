//! What each person tool does, declared once: it reads, or it changes
//! something and can say how in a sentence. Lumi is offered a tool by what is
//! declared here, so a new person tool is usable by Lumi once it has its entry.

use super::lumi_caller::{LumiAsk, Origin};

/// What a Lumi caller is told when it makes an asked-only change that no
/// person asked for in a conversation.
pub(crate) const ASKED_ONLY: &str =
    "Lumi does this only when a person asks for it in the conversation.";

/// What calling a tool does.
pub(crate) enum Effect {
    /// It only reads.
    Reads,
    /// It changes something.
    Changes(Change),
}

/// How a changing tool is told in Lumi's action list and a task's activity.
pub(crate) struct Change {
    /// Past tense, lower case, what goes before the task: "moved", "started",
    /// "commented on", "changed the priority of".
    pub verb: &'static str,
    /// What goes after the task, with `{argument}` filled from the call's
    /// required arguments as written: " to {status}", " to {priority}", "".
    pub rest: &'static str,
    /// The heading its rows are listed under in the panel, if any.
    pub group: Option<&'static str>,
    pub undo: Undo,
    /// Only in a conversation a person started; never on a schedule.
    pub asked_only: bool,
}

/// Whether a change can be put back.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Undo {
    /// When the handler offered an inverse call.
    WhenOffered,
    /// Never: the row says it cannot be undone.
    Never,
}

/// Every tool with an entry below, reading or changing.
#[cfg(test)]
const DECLARED: [&str; 66] = [
    "list_artifacts",
    "list_releases",
    "preview_release",
    "read_artifact",
    "list_projects",
    "list_tasks",
    "read_task",
    "read_comments",
    "list_runs",
    "list_notes",
    "updates",
    "read_checklist",
    "list_proposals",
    "read_split",
    "list_milestones",
    "list_agents",
    "read_costs",
    "read_run",
    "read_effort",
    "create_task",
    "comment",
    "comment_and_resume",
    "answer_question",
    "archive_note",
    "move_task",
    "cancel_run",
    "retry_run",
    "set_priority",
    "accept_proposal",
    "dismiss_proposal",
    "update_task",
    "set_milestone",
    "set_assignee",
    "abandon_task",
    "create_sub_task",
    "link_sub_task",
    "detach_sub_task",
    "reorder_sub_tasks",
    "add_after",
    "remove_after",
    "accept_split",
    "reject_split",
    "plan_again",
    "pass_turn",
    "mark_task",
    "ask_person",
    "answer_lumi",
    "rerun_failed_checks",
    "update_branch",
    "list_routines",
    "read_routine",
    "create_routine",
    "update_routine",
    "stop_routine",
    "start_routine",
    "run_routine",
    "delete_routine",
    "set_time_zone",
    "read_agent_activity",
    "save_note",
    "forget_note",
    "read_release",
    "draft_release",
    "update_release",
    "delete_release",
    "write_release_notes",
];

const fn change(verb: &'static str, rest: &'static str, undo: Undo) -> Effect {
    Effect::Changes(Change {
        verb,
        rest,
        group: None,
        undo,
        asked_only: false,
    })
}

/// A change Lumi makes only when a person asks in the conversation, and
/// that cannot be put back.
const fn asked_only(verb: &'static str, rest: &'static str) -> Effect {
    Effect::Changes(Change {
        verb,
        rest,
        group: None,
        undo: Undo::Never,
        asked_only: true,
    })
}

/// A change Lumi makes only when a person asks in the conversation, and
/// that the handler may offer to put back.
const fn asked_and_undone(verb: &'static str, rest: &'static str) -> Effect {
    Effect::Changes(Change {
        verb,
        rest,
        group: None,
        undo: Undo::WhenOffered,
        asked_only: true,
    })
}

/// What `tool` does. A tool with no entry is taken to change something, so an
/// unlisted tool is never mistaken for a read.
pub(crate) fn effect(tool: &str) -> Effect {
    match tool {
        "list_projects" | "list_tasks" | "read_task" | "read_comments" | "list_runs"
        | "list_notes" | "updates" | "read_checklist" | "list_proposals" | "read_split"
        | "list_milestones" | "list_agents" | "read_costs" | "read_run" | "read_effort"
        | "list_routines" | "read_routine" | "list_releases" | "preview_release" => Effect::Reads,
        "read_agent_activity" | "list_artifacts" | "read_artifact" | "read_release" => {
            Effect::Reads
        }
        "create_task" => change("created", "", Undo::WhenOffered),
        "comment" => change("commented on", "", Undo::WhenOffered),
        "comment_and_resume" => change("commented on and resumed", "", Undo::Never),
        "answer_question" => change("answered the question on", "", Undo::Never),
        "archive_note" => change("archived a note", "", Undo::WhenOffered),
        "move_task" => change("moved", " to {status}", Undo::WhenOffered),
        "cancel_run" => change("cancelled the run on", "", Undo::Never),
        "retry_run" => change("started", "", Undo::Never),
        "set_priority" => change(
            "changed the priority of",
            " to {priority}",
            Undo::WhenOffered,
        ),
        "accept_proposal" => change("accepted a proposed task", "", Undo::Never),
        "dismiss_proposal" => change("dismissed a proposed task", "", Undo::Never),
        "update_task" => change("edited", "", Undo::WhenOffered),
        "set_milestone" => change("set the milestone of", "", Undo::WhenOffered),
        "set_assignee" => change("changed who works on", "", Undo::WhenOffered),
        "abandon_task" => change("abandoned", "", Undo::Never),
        "create_sub_task" => Effect::Changes(Change {
            verb: "created a sub-task of",
            rest: "",
            group: Some("New sub-tasks"),
            undo: Undo::WhenOffered,
            asked_only: false,
        }),
        "link_sub_task" => change("gave", " the sub-task {sub_task}", Undo::WhenOffered),
        "detach_sub_task" => change("detached", " from its parent", Undo::WhenOffered),
        "reorder_sub_tasks" => change("reordered the sub-tasks of", "", Undo::WhenOffered),
        "add_after" => change("queued", " after {after}", Undo::WhenOffered),
        "remove_after" => change("stopped", " waiting for {after}", Undo::WhenOffered),
        "accept_split" => change("accepted the split of", "", Undo::Never),
        "reject_split" => change("rejected the split of", "", Undo::Never),
        "plan_again" => change("sent back to planning", "", Undo::Never),
        "pass_turn" => change("passed the stopped turn on", "", Undo::Never),
        "mark_task" => Effect::Changes(Change {
            verb: "marked",
            rest: " as {as}",
            group: None,
            undo: Undo::WhenOffered,
            asked_only: true,
        }),
        "ask_person" => change("asked a question on", "", Undo::Never),
        "answer_lumi" => change("answered Lumi's question on", "", Undo::Never),
        "rerun_failed_checks" => asked_only("re-ran the failed checks of", ""),
        "update_branch" => asked_only("updated the branch of", " from its base branch"),
        "create_routine" => asked_and_undone("created the routine", " {name}"),
        "update_routine" => asked_and_undone("changed the routine", " {routine}"),
        "stop_routine" => asked_and_undone("stopped the routine", " {routine}"),
        "start_routine" => asked_and_undone("started the routine", " {routine}"),
        "run_routine" => asked_only("ran the routine", " {routine}"),
        "delete_routine" => asked_only("deleted the routine", " {routine}"),
        "draft_release" => asked_only("drafted the release", " {version}"),
        "update_release" => asked_only("changed the release", " {release}"),
        "delete_release" => asked_only("deleted the release", " {release}"),
        "write_release_notes" => asked_only("asked for the notes of a release to be written", ""),
        "set_time_zone" => asked_and_undone("set the time zone", " to {time_zone}"),
        "save_note" => asked_and_undone("remembered", ": {title}"),
        "forget_note" => asked_only("forgot a note", ""),
        _ => change("made a change to", "", Undo::WhenOffered),
    }
}

/// Whether `tool` has its own entry rather than the fallback.
#[cfg(test)]
pub(crate) fn declared(tool: &str) -> bool {
    DECLARED.contains(&tool)
}

/// Whether `tool` only reads.
pub(crate) fn reads(tool: &str) -> bool {
    matches!(effect(tool), Effect::Reads)
}

/// Why a call with `effect` is refused to the caller, if it is. Only Lumi is
/// ever refused here: an asked-only change needs a person to have asked for
/// it in a conversation, which a person calling a tool always has.
pub(crate) fn refusal(effect: &Effect, ask: Option<&LumiAsk>) -> Option<&'static str> {
    let Effect::Changes(change) = effect else {
        return None;
    };
    let ask = ask?;
    (change.asked_only && ask.origin != Origin::Conversation).then_some(ASKED_ONLY)
}

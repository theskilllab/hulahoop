//! The tool registry: one list feeds `tools/list`, argument checking and the
//! call record. Contract version 1: tools and optional arguments may be added;
//! names, required arguments and result fields are never renamed or removed.

use super::{
    activity_tools, artifact_tools, ask_tools, branch_tools, change_tools, checklist_tools,
    comment_resume_tools, folder_tools, link_tools, marker_tools, note_tools, proposal_tools,
    pull_action_tools, pull_request_tools, release_tools, report_tools, repository_tools,
    return_tools, room_tools, routine_tools, split_tools, turn_tools,
};
use anyhow::{anyhow, Result};
use hulahoop_core::memory::KINDS;
use serde_json::{json, Map, Value};
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Run,
    Person,
}

#[derive(Clone, Copy)]
pub(super) enum Type {
    Text,
    Flag,
    Number,
    OneOf(&'static [&'static str]),
    /// A list of objects, each with these fields.
    Objects(&'static [Param]),
}

pub(super) struct Param {
    pub(super) name: &'static str,
    kind: Type,
    required: bool,
    about: &'static str,
}

/// When a tool is offered to a caller of its kind.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum When {
    Always,
    /// Only to a run whose task's repository is open to choose.
    ChoosingRepository,
}

pub(crate) struct Tool {
    pub name: &'static str,
    pub(super) kind: Kind,
    pub(super) when: When,
    pub(super) about: &'static str,
    pub(super) params: &'static [Param],
}

pub(super) const fn required(name: &'static str, kind: Type, about: &'static str) -> Param {
    Param {
        name,
        kind,
        required: true,
        about,
    }
}

pub(super) const fn optional(name: &'static str, kind: Type, about: &'static str) -> Param {
    Param {
        name,
        kind,
        required: false,
        about,
    }
}

pub(super) const OWN_TASK: Param = optional(
    "task",
    Type::Text,
    "The run's own task, by id or key; any other task is refused.",
);
pub(super) const TASK: Param = required("task", Type::Text, "A task id, or a key such as HUL-4.");
pub(super) const WORKSPACE: Param = optional(
    "workspace",
    Type::Text,
    "A workspace id; the server's primary workspace when left out.",
);
const SINCE: Param = optional(
    "since",
    Type::Text,
    "RFC 3339 time; only comments after it.",
);

pub(crate) const VERDICTS: [&str; 3] = ["done", "approved", "changes_requested"];
/// The statuses a person may move a task to. `cancelled` is not a move: a task
/// is abandoned with a reason, in the app.
const STATUSES: [&str; 6] = [
    "backlog",
    "todo",
    "in_progress",
    "in_review",
    "blocked",
    "done",
];
pub(super) const PRIORITIES: [&str; 4] = ["urgent", "high", "medium", "low"];
const MERGES: [&str; 2] = ["before", "after"];
/// One `choose_repository` entry for another repository the work needs.
const OTHER_REPOSITORY: &[Param] = &[
    required("repository", Type::Text, "Another repository of this project, by name."),
    required("plan", Type::Text, "The part of the plan that belongs there; it becomes the new task's description. At most 65536 bytes."),
    required("merge", Type::OneOf(&MERGES), "before or after: whether that repository's change merges before or after this task's."),
    optional("title", Type::Text, "The new task's title, at most 200 characters; this task's title with the repository's name by default."),
];

static TOOLS: &[Tool] = &[
    // --- run token -----------------------------------------------------------
    Tool {
        name: "record_verdict",
        kind: Kind::Run,
        when: When::Always,
        about: "Record how this turn ends. Takes effect when the turn ends and replaces an earlier question or return.",
        params: &[required("verdict", Type::OneOf(&VERDICTS), "done, approved or changes_requested.")],
    },
    Tool {
        name: "ask_question",
        kind: Kind::Run,
        when: When::Always,
        about: "Ask a person a question that blocks the task. Takes effect when the turn ends and replaces an earlier verdict or return.",
        params: &[required("question", Type::Text, "One question a person can answer, at most 4096 bytes.")],
    },
    Tool {
        name: "name_commit",
        kind: Kind::Run,
        when: When::Always,
        about: "Name this turn's commit.",
        params: &[required("title", Type::Text, "An imperative sentence of at most 72 characters.")],
    },
    Tool {
        name: "save_note",
        kind: Kind::Run,
        when: When::Always,
        about: "Save a note to the workspace's memory. At most 3 per run.",
        params: &[
            required("scope", Type::Text, "workspace, project, repository, agent, agent:<name> or person:<name>."),
            required("kind", Type::OneOf(&KINDS), "decision, convention, preference, fact, gotcha, or onboarding (repository only: how to work there; replaces the repository's onboarding note)."),
            required("title", Type::Text, "At most 120 characters."),
            required("body", Type::Text, "At most 600 characters; 4000 for an onboarding note, which keeps its line breaks."),
        ],
    },
    Tool {
        name: "search_notes",
        kind: Kind::Run,
        when: When::Always,
        about: "Search the notes this run can reach.",
        params: &[
            required("query", Type::Text, "Words to match."),
            optional("limit", Type::Number, "How many notes, 10 by default, at most 50."),
        ],
    },
    Tool {
        name: "read_task",
        kind: Kind::Run,
        when: When::Always,
        about: "Read the run's task: its fields, project, pull request and plan.",
        params: &[OWN_TASK],
    },
    Tool {
        name: "read_comments",
        kind: Kind::Run,
        when: When::Always,
        about: "Read the comments on the run's task, oldest first.",
        params: &[OWN_TASK, SINCE],
    },
    Tool {
        name: "list_artifacts",
        kind: Kind::Run,
        when: When::Always,
        about: "List the task's files, its plan and its project's artifacts.",
        params: &[],
    },
    Tool {
        name: "read_artifact",
        kind: Kind::Run,
        when: When::Always,
        about: "Read one artifact from list_artifacts: its text, or its path when it is not text or too large.",
        params: &[required("id", Type::Text, "An id from list_artifacts.")],
    },
    Tool {
        name: "read_pull_request",
        kind: Kind::Run,
        when: When::Always,
        about: "Read the task's pull request: failing checks and unresolved review comments.",
        params: &[],
    },
    Tool {
        name: "choose_repository",
        kind: Kind::Run,
        when: When::ChoosingRepository,
        about: "Name the repository this task's work belongs in. Only offered while the task has none and its project has several. Takes effect when the turn ends with a verdict.",
        params: &[
            required("repository", Type::Text, "The repository's name, as listed in your instructions."),
            required("reason", Type::Text, "One line: why the work belongs there."),
            optional("others", Type::Objects(OTHER_REPOSITORY), "When the work needs changes in other repositories too: one entry per repository, at most 7. When the turn ends with a verdict and a plan.md, a person is asked to accept the split: the task becomes the parent of a sub-task per repository, this one included."),
            OWN_TASK,
        ],
    },
    // --- person --------------------------------------------------------------
    Tool {
        name: "list_projects",
        kind: Kind::Person,
        when: When::Always,
        about: "List a workspace's projects, each with its repositories: GitHub name, base, whether the base has no files yet and why the last fetch failed.",
        params: &[WORKSPACE],
    },
    Tool {
        name: "list_tasks",
        kind: Kind::Person,
        when: When::Always,
        about: "List a workspace's tasks, newest first.",
        params: &[
            WORKSPACE,
            optional("project", Type::Text, "A project id."),
            optional("status", Type::Text, "One status, such as in_progress."),
            optional("include_done", Type::Flag, "Include done and cancelled tasks; false by default."),
            optional("ready", Type::Flag, "true: only Backlog tasks marked Ready. false: only Backlog tasks that are Unplanned. Left out: every task."),
        ],
    },
    Tool {
        name: "read_task",
        kind: Kind::Person,
        when: When::Always,
        about: "Read a task: its fields, project, pull request and plan.",
        params: &[TASK],
    },
    Tool {
        name: "read_comments",
        kind: Kind::Person,
        when: When::Always,
        about: "Read a task's comments, oldest first.",
        params: &[TASK, SINCE],
    },
    Tool {
        name: "list_runs",
        kind: Kind::Person,
        when: When::Always,
        about: "List a task's runs, newest first.",
        params: &[TASK],
    },
    Tool {
        name: "create_task",
        kind: Kind::Person,
        when: When::Always,
        about: "Create a task in the backlog.",
        params: &[
            required("title", Type::Text, "The task's title."),
            optional("body", Type::Text, "The task's description."),
            optional("project", Type::Text, "A project id; none makes a task without a repository."),
            WORKSPACE,
            optional("priority", Type::Text, "urgent, high, medium or low; medium when left out."),
        ],
    },
    Tool {
        name: "comment",
        kind: Kind::Person,
        when: When::Always,
        about: "Comment on a task as yourself.",
        params: &[TASK, required("body", Type::Text, "The comment.")],
    },
    Tool {
        name: "answer_question",
        kind: Kind::Person,
        when: When::Always,
        about: "Answer the question a blocked task waits on, which resumes it. On a task that waits on a proposed split, the answer is read for what it decides: `split` says whether it was accepted, rejected (the answer is the reason the next planning turn reads) or unclear (nothing changed), and `note` says what the person is told. With send_on, the answer is kept on the task for the next agent and the agent that asked gets no turn; refused unless the task waits on an agent's question.",
        params: &[TASK, required("answer", Type::Text, "The answer."), optional("send_on", Type::Flag, "True to answer without a turn: the agent that asked does not run and the task goes where its finished turn would have sent it.")],
    },
    Tool {
        name: "list_notes",
        kind: Kind::Person,
        when: When::Always,
        about: "List a workspace's notes, newest change first.",
        params: &[
            WORKSPACE,
            optional("scope", Type::Text, "workspace, project, repository, agent or person."),
            optional("query", Type::Text, "Words to match."),
            optional("include_archived", Type::Flag, "Include archived and replaced notes; false by default."),
        ],
    },
    Tool {
        name: "archive_note",
        kind: Kind::Person,
        when: When::Always,
        about: "Archive a note, or bring an archived one back.",
        params: &[
            required("id", Type::Text, "The note's id."),
            optional("archived", Type::Flag, "false brings it back; true by default."),
        ],
    },
    Tool {
        name: "move_task",
        kind: Kind::Person,
        when: When::Always,
        about: "Move a task to another status, as dragging its card does. Only a move the workflow allows from where the task is. Moving into a status an agent owns starts a run. A move to done checks the pull request and records the merge, as Merge does: it is refused while the pull request is open, and a task whose pull request merged may go to done from any status. On a task with sub-tasks only todo and backlog are accepted: they move its sub-tasks, and its own status follows from them.",
        params: &[
            TASK,
            required("status", Type::OneOf(&STATUSES), "backlog, todo, in_progress, in_review, blocked or done."),
        ],
    },
    Tool {
        name: "cancel_run",
        kind: Kind::Person,
        when: When::Always,
        about: "Cancel a task's queued or running run, as the Cancel button does. The task stays where it is.",
        params: &[
            TASK,
            optional("run", Type::Text, "The run's id; the task's live run when left out."),
        ],
    },
    Tool {
        name: "retry_run",
        kind: Kind::Person,
        when: When::Always,
        about: "Start the task's last run again, with the same agent, after it failed, timed out or was cancelled.",
        params: &[TASK],
    },
    Tool {
        name: "set_priority",
        kind: Kind::Person,
        when: When::Always,
        about: "Change a task's priority.",
        params: &[
            TASK,
            required("priority", Type::OneOf(&PRIORITIES), "urgent, high, medium or low."),
        ],
    },
    Tool {
        name: "updates",
        kind: Kind::Person,
        when: When::Always,
        about: "What changed since a time: tasks that moved, runs that ended, questions waiting and pull requests ready to review.",
        params: &[
            required("since", Type::Text, "RFC 3339 time; pass the previous answer's `now`."),
            WORKSPACE,
        ],
    },
];

/// The tools a caller of `kind` is offered; `choosing` is whether it is a run
/// whose task's repository is open to choose.
fn offered(kind: Kind, choosing: bool) -> impl Iterator<Item = &'static Tool> {
    TOOLS
        .iter()
        .chain(proposal_tools::TOOLS)
        .chain(checklist_tools::TOOLS)
        .chain(branch_tools::TOOLS)
        .chain(pull_request_tools::TOOLS)
        .chain(folder_tools::TOOLS)
        .chain(repository_tools::TOOLS)
        .chain(change_tools::TOOLS)
        .chain(report_tools::TOOLS)
        .chain(link_tools::TOOLS)
        .chain(split_tools::TOOLS)
        .chain(turn_tools::TOOLS)
        .chain(comment_resume_tools::TOOLS)
        .chain(marker_tools::TOOLS)
        .chain(ask_tools::TOOLS)
        .chain(pull_action_tools::TOOLS)
        .chain(routine_tools::TOOLS)
        .chain(note_tools::TOOLS)
        .chain(activity_tools::TOOLS)
        .chain(artifact_tools::TOOLS)
        .chain(release_tools::TOOLS)
        .chain(return_tools::TOOLS)
        .chain(room_tools::TOOLS)
        .filter(move |tool| tool.kind == kind && (tool.when == When::Always || choosing))
}

pub(crate) fn find(kind: Kind, name: &str, choosing: bool) -> Option<&'static Tool> {
    offered(kind, choosing).find(|tool| tool.name == name)
}

/// The `tools/list` entries for one caller.
pub(crate) fn listed(kind: Kind, choosing: bool) -> Vec<Value> {
    offered(kind, choosing)
        .map(|tool| {
            json!({
                "name": tool.name,
                "description": tool.about,
                "inputSchema": object_schema(tool.params),
            })
        })
        .collect()
}

/// The schema of an object with exactly these fields.
fn object_schema(params: &[Param]) -> Value {
    let properties: Map<String, Value> = params
        .iter()
        .map(|param| (param.name.to_string(), schema(param)))
        .collect();
    let required: Vec<&str> = params
        .iter()
        .filter(|param| param.required)
        .map(|param| param.name)
        .collect();
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    })
}

fn schema(param: &Param) -> Value {
    match param.kind {
        Type::Text => json!({ "type": "string", "description": param.about }),
        Type::Flag => json!({ "type": "boolean", "description": param.about }),
        Type::Number => json!({ "type": "integer", "description": param.about }),
        Type::OneOf(values) => {
            json!({ "type": "string", "enum": values, "description": param.about })
        }
        Type::Objects(fields) => json!({
            "type": "array",
            "items": object_schema(fields),
            "description": param.about,
        }),
    }
}

/// `arguments` checked against the tool's schema: an object, no unknown key,
/// every required argument present, each of its type. A null optional
/// argument counts as left out.
pub(crate) fn validate(tool: &Tool, arguments: Option<&Value>) -> Result<Args, String> {
    let given = match arguments {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(map)) => map.clone(),
        Some(_) => return Err("arguments must be an object".into()),
    };
    checked(tool.name, tool.params, given).map(Args)
}

/// `given` checked against `params`: no unknown key, every required field
/// present, each of its type. `owner` names what the fields belong to.
fn checked(
    owner: &str,
    params: &[Param],
    given: Map<String, Value>,
) -> Result<Map<String, Value>, String> {
    let mut kept = Map::new();
    for (name, value) in given {
        let Some(param) = params.iter().find(|param| param.name == name) else {
            return Err(format!("{owner} takes no argument {name:?}"));
        };
        if value.is_null() {
            continue;
        }
        let value = match param.kind {
            Type::Objects(fields) => Value::Array(checked_items(&name, fields, value)?),
            kind if fits(kind, &value) => value,
            _ => return Err(format!("{name} has the wrong type or value")),
        };
        kept.insert(name, value);
    }
    if let Some(missing) = params
        .iter()
        .find(|param| param.required && !kept.contains_key(param.name))
    {
        return Err(format!("{owner} needs {}", missing.name));
    }
    Ok(kept)
}

fn fits(kind: Type, value: &Value) -> bool {
    match kind {
        Type::Text => value.is_string(),
        Type::Flag => value.is_boolean(),
        Type::Number => value.is_i64(),
        Type::OneOf(values) => value.as_str().is_some_and(|v| values.contains(&v)),
        Type::Objects(_) => false,
    }
}

/// Each item of the list `name`, checked as an object of `fields`.
fn checked_items(name: &str, fields: &[Param], value: Value) -> Result<Vec<Value>, String> {
    let Value::Array(items) = value else {
        return Err(format!("{name} must be a list"));
    };
    items
        .into_iter()
        .enumerate()
        .map(|(index, item)| match item {
            Value::Object(map) => {
                checked(&format!("{name}[{index}]"), fields, map).map(Value::Object)
            }
            _ => Err(format!("{name}[{index}] must be an object")),
        })
        .collect()
}

/// A call's checked arguments.
pub(crate) struct Args(Map<String, Value>);

impl Args {
    pub fn text(&self, name: &str) -> Option<&str> {
        self.0.get(name).and_then(Value::as_str)
    }

    /// A required text argument; `validate` has made sure it is there.
    pub fn given(&self, name: &str) -> &str {
        self.text(name).unwrap_or_default()
    }

    /// Whether the argument was given at all, an empty list included.
    pub fn has(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    pub fn flag(&self, name: &str, default: bool) -> bool {
        self.0.get(name).and_then(Value::as_bool).unwrap_or(default)
    }

    /// The checked items of a list argument; empty when it was left out.
    pub fn items(&self, name: &str) -> Vec<Args> {
        self.0
            .get(name)
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_object().cloned().map(Args))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn number(&self, name: &str) -> Option<i64> {
        self.0.get(name).and_then(Value::as_i64)
    }

    pub fn id(&self, name: &str) -> Result<Option<Uuid>> {
        self.text(name)
            .map(|raw| {
                Uuid::try_parse(raw.trim()).map_err(|_| anyhow!("{name} is not an id: {raw}"))
            })
            .transpose()
    }

    pub fn to_json(&self) -> String {
        Value::Object(self.0.clone()).to_string()
    }
}

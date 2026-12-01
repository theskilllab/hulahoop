//! The tool registry: one list feeds `tools/list`, argument checking and the
//! call record. Contract version 1: tools and optional arguments may be added;
//! names, required arguments and result fields are never renamed or removed.

use anyhow::{anyhow, Result};
use serde_json::{json, Map, Value};
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Run,
    Person,
}

#[derive(Clone, Copy)]
enum Type {
    Text,
    Flag,
    Number,
    OneOf(&'static [&'static str]),
}

struct Param {
    name: &'static str,
    kind: Type,
    required: bool,
    about: &'static str,
}

/// When a tool is offered to a caller of its kind.
#[derive(Clone, Copy, PartialEq, Eq)]
enum When {
    Always,
    /// Only to a run whose task's repository is open to choose.
    ChoosingRepository,
}

pub(crate) struct Tool {
    pub name: &'static str,
    kind: Kind,
    when: When,
    about: &'static str,
    params: &'static [Param],
}

const fn required(name: &'static str, kind: Type, about: &'static str) -> Param {
    Param {
        name,
        kind,
        required: true,
        about,
    }
}

const fn optional(name: &'static str, kind: Type, about: &'static str) -> Param {
    Param {
        name,
        kind,
        required: false,
        about,
    }
}

const OWN_TASK: Param = optional(
    "task",
    Type::Text,
    "The run's own task, by id or key; any other task is refused.",
);
const TASK: Param = required("task", Type::Text, "A task id, or a key such as HUL-4.");
const WORKSPACE: Param = optional(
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
const PRIORITIES: [&str; 4] = ["urgent", "high", "medium", "low"];

static TOOLS: &[Tool] = &[
    // --- run token -----------------------------------------------------------
    Tool {
        name: "record_verdict",
        kind: Kind::Run,
        when: When::Always,
        about: "Record how this turn ends. Takes effect when the turn ends and replaces an earlier question.",
        params: &[required("verdict", Type::OneOf(&VERDICTS), "done, approved or changes_requested.")],
    },
    Tool {
        name: "ask_question",
        kind: Kind::Run,
        when: When::Always,
        about: "Ask a person a question that blocks the task. Takes effect when the turn ends and replaces an earlier verdict.",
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
            required("scope", Type::Text, "workspace, project, agent, agent:<name> or person:<name>."),
            required("kind", Type::OneOf(&hulahoop_core::memory::KINDS), "decision, convention, preference, fact or gotcha."),
            required("title", Type::Text, "At most 120 characters."),
            required("body", Type::Text, "At most 600 characters."),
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
            OWN_TASK,
        ],
    },
    // --- person --------------------------------------------------------------
    Tool {
        name: "list_projects",
        kind: Kind::Person,
        when: When::Always,
        about: "List a workspace's projects.",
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
        about: "Answer the question a blocked task waits on, which resumes it.",
        params: &[TASK, required("answer", Type::Text, "The answer.")],
    },
    Tool {
        name: "list_notes",
        kind: Kind::Person,
        when: When::Always,
        about: "List a workspace's notes, newest change first.",
        params: &[
            WORKSPACE,
            optional("scope", Type::Text, "workspace, project, agent or person."),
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
        about: "Move a task to another status, as dragging its card does. Only a move the workflow allows from where the task is. Moving into a status an agent owns starts a run.",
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
        .filter(move |tool| tool.kind == kind && (tool.when == When::Always || choosing))
}

pub(crate) fn find(kind: Kind, name: &str, choosing: bool) -> Option<&'static Tool> {
    offered(kind, choosing).find(|tool| tool.name == name)
}

/// The `tools/list` entries for one caller.
pub(crate) fn listed(kind: Kind, choosing: bool) -> Vec<Value> {
    offered(kind, choosing)
        .map(|tool| {
            let properties: Map<String, Value> = tool
                .params
                .iter()
                .map(|param| (param.name.to_string(), schema(param)))
                .collect();
            let required: Vec<&str> = tool
                .params
                .iter()
                .filter(|param| param.required)
                .map(|param| param.name)
                .collect();
            json!({
                "name": tool.name,
                "description": tool.about,
                "inputSchema": {
                    "type": "object",
                    "properties": properties,
                    "required": required,
                    "additionalProperties": false,
                },
            })
        })
        .collect()
}

fn schema(param: &Param) -> Value {
    match param.kind {
        Type::Text => json!({ "type": "string", "description": param.about }),
        Type::Flag => json!({ "type": "boolean", "description": param.about }),
        Type::Number => json!({ "type": "integer", "description": param.about }),
        Type::OneOf(values) => {
            json!({ "type": "string", "enum": values, "description": param.about })
        }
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
    let mut kept = Map::new();
    for (name, value) in given {
        let Some(param) = tool.params.iter().find(|param| param.name == name) else {
            return Err(format!("{} takes no argument {name:?}", tool.name));
        };
        if value.is_null() {
            continue;
        }
        let fits = match param.kind {
            Type::Text => value.is_string(),
            Type::Flag => value.is_boolean(),
            Type::Number => value.is_i64(),
            Type::OneOf(values) => value.as_str().is_some_and(|v| values.contains(&v)),
        };
        if !fits {
            return Err(format!("{name} has the wrong type or value"));
        }
        kept.insert(name, value);
    }
    if let Some(missing) = tool
        .params
        .iter()
        .find(|param| param.required && !kept.contains_key(param.name))
    {
        return Err(format!("{} needs {}", tool.name, missing.name));
    }
    Ok(Args(kept))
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

    pub fn flag(&self, name: &str, default: bool) -> bool {
        self.0.get(name).and_then(Value::as_bool).unwrap_or(default)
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

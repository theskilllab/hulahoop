//! The person tools that change a task the way the task panel does (its text,
//! milestone, assignee, abandoning it) and that name the milestones and agents
//! those take. Each calls the code the app's own action calls.

use super::person_tools::{task, workspace};
use super::tools::{optional, required, Args, Kind, Tool, Type, When, TASK, WORKSPACE};
use super::{undo, Touched};
use crate::engine::Engine;
use crate::model::Issue;
use crate::services::issues::TextField;
use crate::services::{AgentService, IssueService, MilestoneService};
use crate::tasks::LOCAL_HUMAN;
use anyhow::{bail, Result};
use serde_json::{json, Value};
use uuid::Uuid;

/// What `set_milestone` and `set_assignee` take to clear.
pub(super) const NONE: &str = "none";

pub(super) static TOOLS: &[Tool] = &[
    Tool {
        name: "update_task",
        kind: Kind::Person,
        when: When::Always,
        about: "Change a task's title, its description or both, as editing them in the task panel does.",
        params: &[
            TASK,
            optional("title", Type::Text, "The new title; runs of spaces become one."),
            optional("body", Type::Text, "The new description, stored as given."),
        ],
    },
    Tool {
        name: "set_milestone",
        kind: Kind::Person,
        when: When::Always,
        about: "Put a task in a milestone of its workspace, or take it out of one.",
        params: &[
            TASK,
            required("milestone", Type::Text, "A milestone id from list_milestones, or none to clear it."),
        ],
    },
    Tool {
        name: "set_assignee",
        kind: Kind::Person,
        when: When::Always,
        about: "Hand a task to an agent of its workspace, to the app's local person, or to nobody.",
        params: &[
            TASK,
            required("assignee", Type::Text, "An agent id from list_agents; me for the app's local person (not necessarily you); none to clear it."),
        ],
    },
    Tool {
        name: "abandon_task",
        kind: Kind::Person,
        when: When::Always,
        about: "Close a task that will not be done, as the Abandon button does: the reason is kept and said in a comment from you.",
        params: &[
            TASK,
            required("reason", Type::Text, "Why the task is abandoned."),
        ],
    },
    Tool {
        name: "list_milestones",
        kind: Kind::Person,
        when: When::Always,
        about: "List a workspace's milestones, oldest first.",
        params: &[WORKSPACE],
    },
    Tool {
        name: "list_agents",
        kind: Kind::Person,
        when: When::Always,
        about: "List a workspace's agents, oldest first.",
        params: &[WORKSPACE],
    },
];

/// Runs one of this module's tools.
pub(super) async fn call(
    engine: &Engine,
    user: Uuid,
    tool: &str,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    match tool {
        "update_task" => {
            let issue = task(engine, user, args, touched).await?;
            update_task(engine, issue, args, touched).await
        }
        "set_milestone" => {
            let issue = task(engine, user, args, touched).await?;
            set_milestone(engine, issue, args, touched).await
        }
        "set_assignee" => {
            let issue = task(engine, user, args, touched).await?;
            set_assignee(engine, issue, args, touched).await
        }
        "abandon_task" => {
            abandon_task(engine, user, task(engine, user, args, touched).await?, args).await
        }
        "list_milestones" => {
            list_milestones(engine, workspace(engine, user, args, touched).await?).await
        }
        "list_agents" => list_agents(engine, workspace(engine, user, args, touched).await?).await,
        other => bail!("no change tool {other}"),
    }
}

/// The task's milestone as `read_task` and `set_milestone` show it.
pub(super) async fn milestone_json(engine: &Engine, issue: &Issue) -> Result<Value> {
    let Some(id) = issue.milestone_id else {
        return Ok(Value::Null);
    };
    let milestone = MilestoneService::new(&engine.db).get(id).await?;
    Ok(json!({ "id": milestone.id, "title": milestone.title }))
}

/// The task's assignee as `read_task` and `set_assignee` show it.
pub(super) async fn assignee_json(engine: &Engine, issue: &Issue) -> Result<Value> {
    Ok(match engine.assignee(issue).await? {
        Some(assignee) => {
            json!({ "type": assignee.kind, "id": assignee.id, "name": assignee.name })
        }
        None => Value::Null,
    })
}

/// Sets what was given, each through the field the task panel writes.
async fn update_task(
    engine: &Engine,
    issue: Issue,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    let title = args.text("title").map(one_line);
    let body = args.text("body");
    if title.is_none() && body.is_none() {
        bail!("update_task needs a title, a body or both");
    }
    if title.as_deref() == Some("") {
        bail!("a task needs a title");
    }
    let issues = IssueService::new(&engine.db);
    if let Some(title) = &title {
        issues.set_text(issue.id, TextField::Title, title).await?;
    }
    if let Some(body) = body {
        issues.set_text(issue.id, TextField::Body, body).await?;
    }
    touched.undo = Some(undo::text(&issue, title.is_some(), body.is_some()));
    let after = issues.get(issue.id).await?;
    Ok(json!({ "key": after.issue_key, "title": after.title, "body": after.body }))
}

/// A title as the app's title field keeps it: on one line, single-spaced.
fn one_line(title: &str) -> String {
    title.split_whitespace().collect::<Vec<_>>().join(" ")
}

async fn set_milestone(
    engine: &Engine,
    issue: Issue,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    let milestone = match args.given("milestone").trim() {
        NONE => None,
        _ => args.id("milestone")?,
    };
    let after = engine.set_issue_milestone(issue.id, milestone).await?;
    touched.undo = Some(undo::milestone(&issue));
    Ok(json!({ "key": after.issue_key, "milestone": milestone_json(engine, &after).await? }))
}

/// `none`, `me` or an agent id, turned into what the app's assignee picker
/// sends; the engine refuses an agent that is not the workspace's.
async fn set_assignee(
    engine: &Engine,
    issue: Issue,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    let named = args.given("assignee").trim();
    let (kind, id) = match named {
        NONE => (None, None),
        LOCAL_HUMAN => (Some("human"), Some(LOCAL_HUMAN)),
        agent => (Some("agent"), Some(agent)),
    };
    engine.assign_issue(issue.id, kind, id).await?;
    touched.undo = Some(undo::assignee(&issue));
    let after = IssueService::new(&engine.db).get(issue.id).await?;
    Ok(json!({ "key": after.issue_key, "assignee": assignee_json(engine, &after).await? }))
}

async fn abandon_task(engine: &Engine, user: Uuid, issue: Issue, args: &Args) -> Result<Value> {
    let reason = args.given("reason").trim();
    if reason.is_empty() {
        bail!("say why the task is abandoned");
    }
    let after = engine
        .abandon_issue_as(issue.id, reason, Some(user))
        .await?;
    Ok(json!({ "key": after.issue_key, "status": after.status }))
}

async fn list_milestones(engine: &Engine, workspace: Uuid) -> Result<Value> {
    let milestones: Vec<Value> = MilestoneService::new(&engine.db)
        .list(workspace)
        .await?
        .into_iter()
        .map(|m| {
            json!({ "id": m.id, "title": m.title, "status": m.status, "project": m.project_id,
                    "target_date": m.target_date })
        })
        .collect();
    Ok(json!({ "milestones": milestones }))
}

/// Never an agent's instructions or connector: a caller needs only to name it.
async fn list_agents(engine: &Engine, workspace: Uuid) -> Result<Value> {
    let agents: Vec<Value> = AgentService::new(&engine.db)
        .list(workspace)
        .await?
        .into_iter()
        .map(|a| json!({ "id": a.id, "name": a.name, "adapter": a.adapter, "model": a.model }))
        .collect();
    Ok(json!({ "agents": agents }))
}

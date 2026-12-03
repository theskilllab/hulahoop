//! The tools for proposed tasks. A run proposes; a person lists what was
//! proposed and accepts or dismisses each one.

use super::person_tools::member;
use super::tools::{optional, required, Args, Kind, Tool, Type, When, PRIORITIES, WORKSPACE};
use super::Touched;
use crate::engine::Engine;
use crate::model::{Issue, Run};
use crate::services::task_proposals::{NewTaskProposal, TaskProposal, STATES};
use crate::services::{AgentService, IssueService, TaskProposalService};
use anyhow::{bail, Result};
use serde_json::{json, Value};
use uuid::Uuid;

/// How many tasks one run may propose. A turn that finds more than this has
/// found a theme, and one proposal that names the theme serves better.
const PROPOSALS_PER_RUN: i64 = 3;
const TITLE_MAX: usize = 120;
const BODY_MAX: usize = 8 * 1024;
const REASON_MAX: usize = 300;

pub(super) static TOOLS: &[Tool] = &[
    Tool {
        name: "propose_task",
        kind: Kind::Run,
        when: When::Always,
        about: "Propose a task for work this turn noticed and will not do: a follow-up, a bug outside the task, debt. It is not filed: a person accepts or dismisses it. At most 3 per run.",
        params: &[
            required("title", Type::Text, "What changes, in a line a person can read alone."),
            required("body", Type::Text, "What to do and how to tell it is done. Name files and what you saw."),
            required("reason", Type::Text, "One line: why this is worth a task."),
        ],
    },
    Tool {
        name: "list_proposals",
        kind: Kind::Person,
        when: When::Always,
        about: "The tasks agents proposed, newest first. Open ones unless a state is named.",
        params: &[
            optional("state", Type::OneOf(&STATES), "open (the default), accepted or dismissed."),
            WORKSPACE,
        ],
    },
    Tool {
        name: "accept_proposal",
        kind: Kind::Person,
        when: When::Always,
        about: "Accept a proposed task: it is filed in Backlog, in the project it came from. Nothing starts until a person moves it.",
        params: &[
            required("proposal", Type::Text, "The proposal's id, from list_proposals."),
            optional("priority", Type::OneOf(&PRIORITIES), "The task's priority; medium when left out."),
        ],
    },
    Tool {
        name: "dismiss_proposal",
        kind: Kind::Person,
        when: When::Always,
        about: "Turn a proposed task down. It is kept, so the same idea is not proposed again.",
        params: &[required("proposal", Type::Text, "The proposal's id, from list_proposals.")],
    },
];

/// `propose_task`: files an open proposal from the run's task.
pub(super) async fn propose(
    engine: &Engine,
    run: &Run,
    issue: &Issue,
    args: &Args,
) -> Result<Value> {
    let title = args.given("title").trim();
    let body = args.given("body").trim();
    let reason = args
        .given("reason")
        .trim()
        .lines()
        .next()
        .unwrap_or_default()
        .trim();
    if title.is_empty() || title.chars().count() > TITLE_MAX {
        bail!("a title has 1 to {TITLE_MAX} characters");
    }
    if body.is_empty() || body.len() > BODY_MAX {
        bail!("a body has 1 to {BODY_MAX} bytes");
    }
    if reason.is_empty() || reason.chars().count() > REASON_MAX {
        bail!("a reason is one line of 1 to {REASON_MAX} characters");
    }
    let proposals = TaskProposalService::new(&engine.db);
    if let Some(standing) = proposals.standing(issue.workspace_id, title).await? {
        // Not an error: the turn carries on, and learns it need not ask again.
        return Ok(json!({
            "proposed": false,
            "already": standing.state,
            "id": standing.id,
        }));
    }
    if proposals.count_of_run(run.id).await? >= PROPOSALS_PER_RUN {
        bail!("a run proposes at most {PROPOSALS_PER_RUN} tasks");
    }
    let filed = proposals
        .create(NewTaskProposal {
            workspace_id: issue.workspace_id,
            project_id: issue.project_id,
            issue_id: issue.id,
            run_id: run.id,
            agent_id: run.agent_id,
            title,
            body,
            reason,
        })
        .await?;
    Ok(json!({
        "proposed": true,
        "id": filed.id,
        "takes_effect": "when a person accepts it",
    }))
}

/// `list_proposals`.
pub(super) async fn list(engine: &Engine, workspace: Uuid, args: &Args) -> Result<Value> {
    let state = args.text("state").unwrap_or("open");
    let rows = TaskProposalService::new(&engine.db)
        .list(workspace, state)
        .await?;
    let mut listed = Vec::with_capacity(rows.len());
    for row in &rows {
        listed.push(entry(engine, row).await?);
    }
    Ok(json!({ "proposals": listed }))
}

/// `accept_proposal`.
pub(super) async fn accept(
    engine: &Engine,
    user: Uuid,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    let proposal = theirs(engine, user, args, touched).await?;
    let (accepted, task) = engine
        .accept_proposal(proposal.id, user, args.text("priority"))
        .await?;
    touched.issue = Some(task.id);
    Ok(json!({
        "id": accepted.id,
        "state": accepted.state,
        "task": { "id": task.id, "key": task.issue_key, "status": task.status },
    }))
}

/// `dismiss_proposal`.
pub(super) async fn dismiss(
    engine: &Engine,
    user: Uuid,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    let proposal = theirs(engine, user, args, touched).await?;
    let dismissed = engine.dismiss_proposal(proposal.id, user).await?;
    Ok(json!({ "id": dismissed.id, "state": dismissed.state }))
}

/// The `proposal` argument, for a member of its workspace. A proposal
/// elsewhere is "no such proposal", as a task elsewhere is "no such task".
async fn theirs(
    engine: &Engine,
    user: Uuid,
    args: &Args,
    touched: &mut Touched,
) -> Result<TaskProposal> {
    let Some(id) = args.id("proposal")? else {
        bail!("name the proposal by its id");
    };
    let found = TaskProposalService::new(&engine.db).find(id).await?;
    let Some(proposal) = found else {
        bail!("no such proposal: {id}");
    };
    if member(engine, user, proposal.workspace_id).await.is_err() {
        bail!("no such proposal: {id}");
    }
    touched.workspace = Some(proposal.workspace_id);
    Ok(proposal)
}

/// A proposal as a person reads it: with the agent's name and the keys of
/// the task it came from and the task it became.
async fn entry(engine: &Engine, proposal: &TaskProposal) -> Result<Value> {
    let agent = match proposal.agent_id {
        Some(agent) => AgentService::new(&engine.db).find(agent).await?,
        None => None,
    };
    let issues = IssueService::new(&engine.db);
    let from = match proposal.issue_id {
        Some(issue) => issues.find(issue).await?,
        None => None,
    };
    let task = match proposal.task_id {
        Some(task) => issues.find(task).await?,
        None => None,
    };
    Ok(json!({
        "id": proposal.id,
        "title": proposal.title,
        "body": proposal.body,
        "reason": proposal.reason,
        "state": proposal.state,
        "proposed_by": agent.map(|agent| agent.name),
        "from_task": from.map(|task| task.issue_key),
        "task": task.map(|task| task.issue_key),
        "created_at": proposal.created_at,
    }))
}

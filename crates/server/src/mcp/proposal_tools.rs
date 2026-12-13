//! The tools for proposed tasks. A run proposes; a person lists what was
//! proposed and accepts or dismisses each one.

use super::tools::{optional, required, Args, Kind, Tool, Type, When, PRIORITIES, WORKSPACE};
use super::Touched;
use crate::engine::Engine;
use crate::model::{Issue, Run};
use crate::services::task_proposals::{Listed, NewTaskProposal, TaskProposal, STATES};
use crate::services::TaskProposalService;
use anyhow::{bail, Result};
use serde_json::{json, Value};
use uuid::Uuid;

/// How many open proposals an agent is shown before it may file one: enough
/// to spot a repeat in other words, few enough to read in one go.
const SHOWN_MAX: i64 = 30;
const TITLE_MAX: usize = 120;
const BODY_MAX: usize = 8 * 1024;
const REASON_MAX: usize = 300;

pub(super) static TOOLS: &[Tool] = &[
    Tool {
        name: "propose_task",
        kind: Kind::Run,
        when: When::Always,
        about: "Propose a task for work this turn found and will not do: a bug outside the task, work the task leaves unfinished, or debt that will cost someone later. Not for polish, a nicety or a small tidy-up: name those in your handover. One per run. When the project has open proposals, the first call files nothing and shows them: call again with `seen` only if none of them is the same work in other words. A proposal is not a task: a person accepts or dismisses it.",
        params: &[
            required("title", Type::Text, "What changes, in a line a person can read alone."),
            required("body", Type::Text, "What to do and how to tell it is done. Name files and what you saw."),
            required("reason", Type::Text, "One line: why this is worth a task."),
            optional("seen", Type::Text, "The `newest` id from the open proposals this tool showed you. Leave it out on the first call."),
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
    let seen = args.id("seen")?;
    let proposals = TaskProposalService::new(&engine.db);
    if let Some(standing) = proposals.standing(issue.workspace_id, title).await? {
        // Not an error: the turn carries on, and learns it need not ask again.
        return Ok(json!({
            "proposed": false,
            "already": standing.state,
            "id": standing.id,
        }));
    }
    if let Some(earlier) = proposals.of_run(run.id).await? {
        bail!(
            "this run already proposed \"{}\"; a run proposes one task",
            earlier.title
        );
    }
    if let Some(shown) = unseen(&proposals, issue, seen).await? {
        return Ok(shown);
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

/// The project's open proposals, as the result that files nothing, unless
/// `seen` names the newest of them. `None` when the proposal may be filed:
/// the project has none open, or the agent was shown them all.
async fn unseen(
    proposals: &TaskProposalService<'_>,
    issue: &Issue,
    seen: Option<Uuid>,
) -> Result<Option<Value>> {
    let open = proposals
        .open_in(issue.workspace_id, issue.project_id, SHOWN_MAX)
        .await?;
    let Some(newest) = open.first().map(|row| row.proposal.id) else {
        return Ok(None);
    };
    if seen == Some(newest) {
        return Ok(None);
    }
    let total = proposals
        .count_open_in(issue.workspace_id, issue.project_id)
        .await?;
    let not_shown = total - open.len() as i64;
    let open: Vec<Value> = open
        .into_iter()
        .map(|row| json!({ "title": row.proposal.title, "from_task": row.from_key }))
        .collect();
    // Not an error: the agent reads the list and decides whether to call again.
    Ok(Some(json!({
        "proposed": false,
        "open": open,
        "newest": newest,
        "not_shown": not_shown,
        "next": format!("If one of these is the same work in other words, do not propose it again. Otherwise call propose_task again with seen set to {newest}."),
    })))
}

/// `list_proposals`.
pub(super) async fn list(engine: &Engine, workspace: Uuid, args: &Args) -> Result<Value> {
    let state = args.text("state").unwrap_or("open");
    let rows = TaskProposalService::new(&engine.db)
        .listed(workspace, state)
        .await?;
    let listed: Vec<Value> = rows.into_iter().map(entry).collect();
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
    let proposal = engine.proposal_of(id, user).await?;
    touched.workspace = Some(proposal.workspace_id);
    Ok(proposal)
}

/// A proposal as a person reads it: with the agent's name and the keys of
/// the task it came from and the task it became.
fn entry(row: Listed) -> Value {
    let proposal = row.proposal;
    json!({
        "id": proposal.id,
        "title": proposal.title,
        "body": proposal.body,
        "reason": proposal.reason,
        "state": proposal.state,
        "proposed_by": row.proposed_by,
        "from_task": row.from_key,
        "task": row.task_key,
        "created_at": proposal.created_at,
    })
}

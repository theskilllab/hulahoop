//! Tasks agents proposed, through GraphQL: the Inbox lists a workspace's open
//! ones and accepts or dismisses one or many. Each decision goes through the
//! engine method the MCP tools `accept_proposal` and `dismiss_proposal` call,
//! with the same refusals.

use super::{engine, signed_in};
use crate::engine::{priority as checked_priority, Engine};
use crate::services::task_proposals::{Listed, TaskProposal as Row};
use crate::services::TaskProposalService;
use anyhow::{Error, Result};
use async_graphql::{Context, SimpleObject};
use uuid::Uuid;

/// A task a proposal names: the one it came from or the one it became.
#[derive(SimpleObject)]
pub struct ProposalTask {
    pub id: Uuid,
    pub key: String,
    pub title: String,
}

/// A task an agent proposed, as the Inbox shows it.
#[derive(SimpleObject)]
pub struct TaskProposal {
    pub id: Uuid,
    pub title: String,
    /// What to do, in full.
    pub body: String,
    pub reason: String,
    /// open, accepted or dismissed.
    pub state: String,
    /// RFC 3339.
    pub created_at: String,
    pub project_id: Option<Uuid>,
    /// The agent's name; none when the agent is gone.
    pub proposed_by: Option<String>,
    /// The task the agent was working on; none when it was deleted.
    pub from_task: Option<ProposalTask>,
    /// The task it became, once accepted.
    pub task: Option<ProposalTask>,
}

/// What one call did to one proposal of a bulk accept or dismiss.
#[derive(SimpleObject)]
pub struct ProposalOutcome {
    pub id: Uuid,
    /// The proposal's state after the call; none when the caller has no such
    /// proposal.
    pub state: Option<String>,
    /// The task this call filed, when it accepted the proposal.
    pub task: Option<ProposalTask>,
    /// Why nothing happened to this one.
    pub error: Option<String>,
}

/// Where a task filed from a proposal came from, for its task panel.
#[derive(SimpleObject)]
pub struct ProposalOrigin {
    pub proposed_by: Option<String>,
    pub reason: String,
    pub from_task: Option<ProposalTask>,
}

/// A task by its id, key and title, when all three are known.
fn task(id: Option<Uuid>, key: Option<String>, title: Option<String>) -> Option<ProposalTask> {
    Some(ProposalTask {
        id: id?,
        key: key?,
        title: title?,
    })
}

impl From<Listed> for TaskProposal {
    fn from(row: Listed) -> Self {
        let p = row.proposal;
        Self {
            from_task: task(p.issue_id, row.from_key, row.from_title),
            task: task(p.task_id, row.task_key, row.task_title),
            id: p.id,
            title: p.title,
            body: p.body,
            reason: p.reason,
            state: p.state,
            created_at: p.created_at.to_rfc3339(),
            project_id: p.project_id,
            proposed_by: row.proposed_by,
        }
    }
}

/// A workspace's open proposals, newest first; an error for a non-member.
pub(super) async fn open(
    ctx: &Context<'_>,
    workspace_id: Uuid,
) -> async_graphql::Result<Vec<TaskProposal>> {
    let user = signed_in(ctx)?;
    let rows = engine(ctx).proposals_of(workspace_id, user, "open").await?;
    Ok(rows.into_iter().map(TaskProposal::from).collect())
}

/// Accept each proposal in `ids`, in order. One that cannot be accepted
/// does not stop the others: two people triaging at once would otherwise
/// keep failing each other.
pub(super) async fn accept(
    ctx: &Context<'_>,
    ids: Vec<Uuid>,
    priority: Option<String>,
) -> async_graphql::Result<Vec<ProposalOutcome>> {
    let user = signed_in(ctx)?;
    let priority = checked_priority(priority.as_deref())?;
    let engine = engine(ctx);
    let mut outcomes = Vec::with_capacity(ids.len());
    for id in ids {
        let accepted = accept_one(engine, id, user, priority).await;
        outcomes.push(match accepted {
            Ok(outcome) => outcome,
            Err(error) => failed(engine, id, user, error).await,
        });
    }
    Ok(outcomes)
}

async fn accept_one(
    engine: &Engine,
    id: Uuid,
    user: Uuid,
    priority: &str,
) -> Result<ProposalOutcome> {
    engine.proposal_of(id, user).await?;
    let (accepted, issue) = engine.accept_proposal(id, user, Some(priority)).await?;
    Ok(ProposalOutcome {
        id,
        state: Some(accepted.state),
        task: Some(ProposalTask {
            id: issue.id,
            key: issue.issue_key,
            title: issue.title,
        }),
        error: None,
    })
}

/// Dismiss each proposal in `ids`, in order, as `accept` does.
pub(super) async fn dismiss(
    ctx: &Context<'_>,
    ids: Vec<Uuid>,
) -> async_graphql::Result<Vec<ProposalOutcome>> {
    let user = signed_in(ctx)?;
    let engine = engine(ctx);
    let mut outcomes = Vec::with_capacity(ids.len());
    for id in ids {
        let dismissed = dismiss_one(engine, id, user).await;
        outcomes.push(match dismissed {
            Ok(proposal) => ProposalOutcome {
                id,
                state: Some(proposal.state),
                task: None,
                error: None,
            },
            Err(error) => failed(engine, id, user, error).await,
        });
    }
    Ok(outcomes)
}

async fn dismiss_one(engine: &Engine, id: Uuid, user: Uuid) -> Result<Row> {
    engine.proposal_of(id, user).await?;
    engine.dismiss_proposal(id, user).await
}

/// The outcome of a proposal nothing happened to: its state as it stands,
/// unless the caller may not see it.
async fn failed(engine: &Engine, id: Uuid, user: Uuid, error: Error) -> ProposalOutcome {
    let state = engine.proposal_of(id, user).await.ok().map(|p| p.state);
    ProposalOutcome {
        id,
        state,
        task: None,
        error: Some(error.to_string()),
    }
}

/// Where a task came from, when a proposal became it.
pub(super) async fn origin(
    ctx: &Context<'_>,
    task_id: Uuid,
) -> async_graphql::Result<Option<ProposalOrigin>> {
    let found = TaskProposalService::new(&engine(ctx).db)
        .of_task(task_id)
        .await?;
    Ok(found.map(|row| ProposalOrigin {
        from_task: task(row.proposal.issue_id, row.from_key, row.from_title),
        proposed_by: row.proposed_by,
        reason: row.proposal.reason,
    }))
}

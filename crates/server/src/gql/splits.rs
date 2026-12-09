//! A proposed split through GraphQL: the card a person reads while the task
//! waits on it, and its Accept and Reject buttons. The rules are the
//! engine's (`split_proposals.rs`); the buttons call what `accept_split` and
//! `reject_split` call, and are never read for meaning.

use super::{engine, signed_in};
use crate::engine::Engine;
use crate::model::Issue;
use crate::services::split_proposals::SplitProposal;
use crate::services::{AgentService, IssueService, RepoService};
use crate::split_proposals::{After, Entry};
use async_graphql::{Context, SimpleObject};
use std::collections::HashMap;
use uuid::Uuid;

/// A split a planning turn proposed, as the card shows it.
#[derive(SimpleObject)]
#[graphql(name = "SplitProposal")]
pub struct SplitCard {
    pub id: Uuid,
    pub reason: String,
    /// The agent that proposed it, by name.
    pub proposed_by: Option<String>,
    pub created_at: String,
    /// In the order they start.
    pub sub_tasks: Vec<ProposedSubTask>,
    /// Keys of the sub-tasks the split keeps: started or finished.
    pub keeps: Vec<String>,
    /// Keys of the unstarted sub-tasks accepting it replaces.
    pub replaces: Vec<String>,
    /// A typed answer decided nothing, and the person was asked again.
    pub asked_again: bool,
    /// A decision model is connected to read a typed answer.
    pub reads_answers: bool,
}

/// One sub-task of a proposed split.
#[derive(SimpleObject)]
pub struct ProposedSubTask {
    /// From 1.
    pub position: i32,
    pub title: String,
    pub plan: String,
    /// Named only when the project has several repositories.
    pub repository: Option<String>,
    /// Earlier positions and keys of started sub-tasks it starts after.
    pub after: Vec<String>,
}

/// The split `issue` waits on; none when it waits on nothing of the kind.
pub(super) async fn proposal(
    ctx: &Context<'_>,
    issue: &Issue,
) -> async_graphql::Result<Option<SplitCard>> {
    let engine = engine(ctx);
    let Some(open) = engine.split_waited_on(issue).await? else {
        return Ok(None);
    };
    let standing = engine.standing_of(issue.id).await?;
    let keys = |issues: &[Issue]| issues.iter().map(|sub| sub.issue_key.clone()).collect();
    let proposed_by = match open.agent_id {
        Some(agent) => AgentService::new(&engine.db)
            .find(agent)
            .await?
            .map(|agent| agent.name),
        None => None,
    };
    Ok(Some(SplitCard {
        id: open.id,
        reason: open.reason.clone(),
        proposed_by,
        created_at: open.created_at.clone(),
        sub_tasks: sub_tasks(engine, issue, &open).await?,
        keeps: keys(&standing.kept),
        replaces: keys(&standing.replaced),
        asked_again: open.unclear_at.is_some(),
        reads_answers: engine.decision_model().await?.is_some(),
    }))
}

async fn sub_tasks(
    engine: &Engine,
    issue: &Issue,
    open: &SplitProposal,
) -> async_graphql::Result<Vec<ProposedSubTask>> {
    let repos = match issue.project_id {
        Some(project) => RepoService::new(&engine.db).of_project(project).await?,
        None => vec![],
    };
    let repo_names: HashMap<Uuid, String> = if repos.len() >= 2 {
        repos.into_iter().map(|repo| (repo.id, repo.name)).collect()
    } else {
        HashMap::new()
    };
    let entries: Vec<Entry> = serde_json::from_str(&open.entries)?;
    let mut listed = Vec::with_capacity(entries.len());
    for (index, entry) in entries.into_iter().enumerate() {
        let mut after = Vec::with_capacity(entry.after.len());
        for link in &entry.after {
            after.push(match link {
                After::Position { position } => position.to_string(),
                After::Task { task } => IssueService::new(&engine.db)
                    .find(*task)
                    .await?
                    .map(|sub| sub.issue_key)
                    .unwrap_or_default(),
            });
        }
        listed.push(ProposedSubTask {
            position: index as i32 + 1,
            repository: entry.repo_id.and_then(|id| repo_names.get(&id).cloned()),
            title: entry.title,
            plan: entry.plan,
            after,
        });
    }
    Ok(listed)
}

/// The Accept split button.
pub(super) async fn accept(ctx: &Context<'_>, issue_id: Uuid) -> async_graphql::Result<Issue> {
    let user = signed_in(ctx)?;
    Ok(engine(ctx).accept_split(issue_id, user).await?.parent)
}

/// The Reject button, with the reason the person gave, if any.
pub(super) async fn reject(
    ctx: &Context<'_>,
    issue_id: Uuid,
    reason: Option<String>,
) -> async_graphql::Result<Issue> {
    let user = signed_in(ctx)?;
    Ok(engine(ctx)
        .reject_split(issue_id, reason.as_deref(), user)
        .await?)
}

//! What a person does with a task an agent proposed: accept it, which files a
//! task in Backlog, or dismiss it. Backlog belongs to a person, so an accepted
//! proposal still starts nothing by itself.

use crate::engine::Engine;
use crate::model::Issue;
use crate::services::task_proposals::{Listed, TaskProposal};
use crate::services::{AgentService, IssueService, MemberService, TaskProposalService};
use crate::tasks::NewIssue;
use anyhow::{bail, Result};
use uuid::Uuid;

impl Engine {
    /// A proposal `user` may decide. One in a workspace they are not a
    /// member of is "no such proposal", as a task elsewhere is "no such task".
    pub async fn proposal_of(&self, id: Uuid, user: Uuid) -> Result<TaskProposal> {
        let found = TaskProposalService::new(&self.db).find(id).await?;
        let Some(proposal) = found else {
            bail!("no such proposal: {id}");
        };
        if !MemberService::new(&self.db)
            .is_member(proposal.workspace_id, user)
            .await?
        {
            bail!("no such proposal: {id}");
        }
        Ok(proposal)
    }

    /// A workspace's proposals in one state, newest first, for a member of it.
    pub async fn proposals_of(
        &self,
        workspace: Uuid,
        user: Uuid,
        state: &str,
    ) -> Result<Vec<Listed>> {
        if !MemberService::new(&self.db)
            .is_member(workspace, user)
            .await?
        {
            bail!("you are not a member of this workspace");
        }
        TaskProposalService::new(&self.db)
            .listed(workspace, state)
            .await
    }

    /// Turn an open proposal into a Backlog task in the project it came from,
    /// and say on the task who proposed it and why.
    pub async fn accept_proposal(
        &self,
        id: Uuid,
        by: Uuid,
        priority: Option<&str>,
    ) -> Result<(TaskProposal, Issue)> {
        let proposals = TaskProposalService::new(&self.db);
        let proposal = proposals.get(id).await?;
        // Claimed before the task is filed, so two people accepting at once
        // file one task and not two.
        if !proposals.decide(id, "accepted", by).await? {
            bail!("that proposal was already {}", proposal.state);
        }
        let filed = self
            .create_issue(NewIssue {
                workspace_id: Some(proposal.workspace_id),
                project_id: proposal.project_id,
                title: proposal.title.clone(),
                body: format!(
                    "{}\n\n---\n{}",
                    proposal.body,
                    self.origin_of(&proposal).await?
                ),
                priority: priority.map(str::to_string),
                ..NewIssue::default()
            })
            .await;
        let issue = match filed {
            Ok(issue) => issue,
            Err(error) => {
                proposals.reopen(id).await?;
                return Err(error);
            }
        };
        proposals.set_task(id, issue.id).await?;
        Ok((proposals.get(id).await?, issue))
    }

    /// Turn an open proposal down. It is kept, so the same idea is not filed
    /// again.
    pub async fn dismiss_proposal(&self, id: Uuid, by: Uuid) -> Result<TaskProposal> {
        let proposals = TaskProposalService::new(&self.db);
        let proposal = proposals.get(id).await?;
        if !proposals.decide(id, "dismissed", by).await? {
            bail!("that proposal was already {}", proposal.state);
        }
        proposals.get(id).await
    }

    /// The line a filed task carries about where it came from.
    async fn origin_of(&self, proposal: &TaskProposal) -> Result<String> {
        let agent = match proposal.agent_id {
            Some(agent) => AgentService::new(&self.db).find(agent).await?,
            None => None,
        };
        let agent = agent.map_or_else(|| "an agent".to_string(), |agent| agent.name);
        let task = match proposal.issue_id {
            Some(issue) => IssueService::new(&self.db).find(issue).await?,
            None => None,
        };
        let from = task.map_or_else(String::new, |task| {
            format!(" while working on {}", task.issue_key)
        });
        Ok(format!("Proposed by {agent}{from}: {}", proposal.reason))
    }
}

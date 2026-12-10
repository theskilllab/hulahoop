//! A person sends a parent back to planning. A parent never runs otherwise,
//! and no status means "planning", so this is an explicit action.

use crate::engine::Engine;
use crate::model::Run;
use crate::services::{AgentService, IssueService, RunService, SplitProposalService};
use crate::waits::Asked;
use anyhow::{bail, Result};
use hulahoop_core::AuthorType;
use uuid::Uuid;

impl Engine {
    /// Starts a planning turn on a parent, by the agent that proposed its
    /// split when it is still there. The turn's input lists the sub-tasks; a
    /// split it proposes replaces only those that have not started.
    pub async fn plan_again(&self, issue_id: Uuid, by: Uuid) -> Result<Run> {
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        let key = &issue.issue_key;
        if !self.is_parent(issue.id).await? {
            bail!("{key} has no sub-tasks; move it to the status that plans it");
        }
        if issue.status_enum().is_terminal() {
            bail!(
                "{key} is {}; a finished task is not planned again",
                issue.status_enum().title()
            );
        }
        let runs = RunService::new(&self.db);
        if runs.live_on(issue.id).await?.is_some() {
            bail!("a run is live on {key}; let it finish or cancel it first");
        }
        let splits = SplitProposalService::new(&self.db);
        if splits.open_of(issue.id).await?.is_some() {
            bail!("a split is proposed for {key}; accept or reject the proposed split first");
        }
        let proposer = splits
            .newest_of(issue.id)
            .await?
            .and_then(|split| split.agent_id);
        let agent = match proposer {
            Some(id) => AgentService::new(&self.db)
                .find(id)
                .await?
                .map(|agent| agent.id),
            None => None,
        };
        let previous = runs.newest_succeeded(issue.id, false, None).await?;
        let run = self
            .start_run_spending(issue.id, agent, previous, false, Asked::PlanAgain, None)
            .await?;
        let person = self.author_name("human", Some(&by.to_string())).await?;
        self.comment(
            issue.id,
            AuthorType::Server,
            None,
            &format!("{person} sent {key} back to planning. A split it proposes replaces only the sub-tasks that have not started."),
            false,
        )
        .await?;
        Ok(run)
    }
}

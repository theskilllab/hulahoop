//! Who the workflow names to take the next turn on a task.

use super::*;
use crate::services::AgentService;
use hulahoop_core::workflow::Owner;

impl Engine {
    /// The agent a workflow name stands for: the agent of that name, or for
    /// `any` the one that has waited longest. None when nobody answers to it.
    pub(crate) async fn turn_agent_id(
        &self,
        workspace_id: Uuid,
        named: Option<&str>,
    ) -> Result<Option<Uuid>> {
        let found = self.agent_for_name(workspace_id, named).await?;
        match (found, named) {
            (None, Some(name)) if name.eq_ignore_ascii_case("any") => {
                AgentService::new(&self.db)
                    .least_recently_run(workspace_id)
                    .await
            }
            (found, _) => Ok(found),
        }
    }

    /// The agent a start without a chosen agent would run on this task now.
    pub async fn next_agent(&self, issue: &Issue) -> Result<Option<Agent>> {
        let named = self.next_turn_agent(issue).await?;
        let Some(id) = self
            .turn_agent_id(issue.workspace_id, named.as_deref())
            .await?
        else {
            return Ok(None);
        };
        Ok(Some(AgentService::new(&self.db).get(id).await?))
    }

    /// The agent the workflow gives the task to once `finished` has had its
    /// turn in `status`: the next agent the status still owes a turn, else
    /// the first agent of the status it hands over to. None on a parent, when
    /// the task goes to a person, or when nobody answers to the names. Writes
    /// nothing.
    ///
    /// It predicts what `advance_after_turn` does and must follow it step by
    /// step when that changes.
    pub(crate) async fn agent_after_turn(
        &self,
        issue: &Issue,
        status: IssueStatus,
        finished: Uuid,
    ) -> Result<Option<Agent>> {
        if self.is_parent(issue.id).await? {
            return Ok(None);
        }
        let workspace = issue.workspace_id;
        let after = issue_after_turn(issue, status, finished);
        let name = match self.next_turn_agent(&after).await? {
            Some(name) => Some(name),
            None => self.first_agent_after_handover(workspace, status).await?,
        };
        let Some(id) = self.agent_for_name(workspace, name.as_deref()).await? else {
            return Ok(None);
        };
        Ok(Some(AgentService::new(&self.db).get(id).await?))
    }

    /// The status a task (not a parent) is in once `finished` has had its turn
    /// in `status`: `status` while it still owes someone a turn, else the
    /// status it hands over to. Writes nothing.
    ///
    /// Like [`Self::agent_after_turn`], it predicts `advance_after_turn`.
    pub(crate) async fn status_after_turn(
        &self,
        issue: &Issue,
        status: IssueStatus,
        finished: Uuid,
    ) -> Result<IssueStatus> {
        let after = issue_after_turn(issue, status, finished);
        if self.next_turn_agent(&after).await?.is_some() {
            return Ok(status);
        }
        Ok(self
            .workflow_handoff(issue.workspace_id, status)
            .await?
            .unwrap_or(IssueStatus::InReview))
    }

    /// The first name the status after `status` gives a turn to, when an
    /// agent owns that status and someone answers to the name.
    async fn first_agent_after_handover(
        &self,
        workspace: Uuid,
        status: IssueStatus,
    ) -> Result<Option<String>> {
        let target = self
            .workflow_handoff(workspace, status)
            .await?
            .unwrap_or(IssueStatus::InReview);
        if self.workflow_owner(workspace, target).await? != Owner::Agent {
            return Ok(None);
        }
        for name in self.turn_agents(workspace, target).await? {
            if self.agent_for_name(workspace, Some(&name)).await?.is_some() {
                return Ok(Some(name));
            }
        }
        Ok(None)
    }
}

/// The task as it stands once `finished` has had its turn in `status`.
fn issue_after_turn(issue: &Issue, status: IssueStatus, finished: Uuid) -> Issue {
    let mut served: Vec<String> = serde_json::from_str(&issue.turn_served).unwrap_or_default();
    if !served.contains(&finished.to_string()) {
        served.push(finished.to_string());
    }
    Issue {
        status: status.as_str().to_string(),
        turn_served: serde_json::json!(served).to_string(),
        ..issue.clone()
    }
}

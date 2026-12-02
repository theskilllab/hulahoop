//! Who the workflow names to take the next turn on a task.

use super::*;
use crate::services::AgentService;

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
}

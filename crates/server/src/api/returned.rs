//! The return a run is handed (`returned`): an agent after it in the status
//! gave the task back because this agent's output must change.

use crate::engine::Engine;
use crate::model::Run;
use crate::services::{AgentService, RunService};
use hulahoop_core::runspec::ReturnedInput;
use uuid::Uuid;

/// The return the turn before `run` made to `run`'s agent, if it made one.
/// It is read from the newest succeeded run on the task, not the run's
/// parent, so a retry of the agent the task was returned to still reads it.
pub(crate) async fn run_returned(
    engine: &Engine,
    issue_id: Uuid,
    run: &Run,
) -> anyhow::Result<Option<ReturnedInput>> {
    let Some(returned) = RunService::new(&engine.db)
        .returned_before(issue_id, run.id, run.agent_id)
        .await?
    else {
        return Ok(None);
    };
    let by = AgentService::new(&engine.db)
        .find(returned.by)
        .await?
        .map_or_else(|| "another agent".to_string(), |agent| agent.name);
    Ok(Some(ReturnedInput {
        by,
        reason: returned.reason,
    }))
}

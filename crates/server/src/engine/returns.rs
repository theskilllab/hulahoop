//! An agent returns its task to an earlier agent of the same status, because
//! that agent's output (the plan, the tests) must change before its own turn
//! can go on.
//!
//! The return is recorded during the turn (`return_task`) and carried out
//! when the turn succeeds: the earlier agent is owed a turn again and the
//! returner, still unserved, follows in the workflow's order. The same pair
//! returns once per stay in a status; the second time a person decides.

use super::Engine;
use crate::model::{Agent, Issue, Run};
use crate::services::runs::TurnResult;
use crate::services::{AgentService, IssueService, RunService};
use anyhow::{bail, Result};
use hulahoop_core::{AuthorType, IssueEvent, IssueStatus};
use uuid::Uuid;

/// A return a turn recorded, read when the turn ends.
pub(crate) struct TurnReturn {
    /// `None` when the agent it was returned to has been removed since.
    pub to: Option<Uuid>,
    pub reason: String,
}

impl TurnReturn {
    /// The return in what a turn recorded: a turn that ends this way has a
    /// reason.
    pub(crate) fn of(result: &TurnResult) -> Option<Self> {
        result.return_reason.as_ref().map(|reason| Self {
            to: result.return_to,
            reason: reason.clone(),
        })
    }
}

/// What `return_task` recorded, for its answer.
pub(crate) struct RecordedReturn {
    /// The name of the agent the task goes back to.
    pub to: String,
    pub status: IssueStatus,
    /// This pair has returned the task in this status before, so this return
    /// will go to a person instead.
    pub again: bool,
}

impl Engine {
    /// Record that `run`'s turn ends by returning its task to the agent `to`.
    /// Refused, recording nothing, unless `to` comes before the caller in the
    /// document's order for the task's status.
    pub(crate) async fn record_return(
        &self,
        run: &Run,
        issue: &Issue,
        to: &str,
        reason: &str,
    ) -> Result<RecordedReturn> {
        let issue = IssueService::new(&self.db).get(issue.id).await?;
        if issue.onboards_repo_id.is_some() {
            bail!("an onboarding task is not returned; to ask a person, call ask_question");
        }
        if self.is_parent(issue.id).await? {
            bail!("a task with sub-tasks is not returned: its status follows from its sub-tasks");
        }
        let status = issue.status_enum();
        let order = self.status_order(&issue).await?;
        let Some(targets) = targets_of(&order, run.agent_id) else {
            let caller = self.agent_name(run.agent_id, "This agent").await?;
            bail!(
                "{caller} has no turn in {} per WORKFLOWS.md, so it cannot return the task. To ask a person, call ask_question.",
                status.title()
            );
        };
        let names = target_names(targets);
        let found = self.agent_for_name(issue.workspace_id, Some(to)).await?;
        let Some(agent) = found.and_then(|id| order.iter().find(|agent| agent.id == id)) else {
            bail!(
                "{} has no turn in {} per WORKFLOWS.md. A task is returned only to an agent that comes before you in the same status: {names}.",
                to.trim().trim_start_matches('@'),
                status.title()
            );
        };
        if !targets.iter().any(|target| target.id == agent.id) {
            bail!(
                "{} does not come before you in {}. A task is returned only to an agent before you: {names}. To hand your own work on, call record_verdict.",
                agent.name,
                status.title()
            );
        }
        RunService::new(&self.db)
            .record_return(run.id, agent.id, reason)
            .await?;
        Ok(RecordedReturn {
            to: agent.name.clone(),
            status,
            again: returned_pairs(&issue).contains(&pair(run.agent_id, agent.id)),
        })
    }

    /// Carry out the return a succeeded turn recorded. Its reason is posted
    /// whatever happens; the rest only while the task is still in a status
    /// its agents work, since a person may have moved it meanwhile.
    pub(super) async fn carry_out_return(&self, run: &Run, returned: &TurnReturn) -> Result<()> {
        let issue = IssueService::new(&self.db).get(run.issue_id).await?;
        let to_name = match returned.to {
            Some(id) => self.agent_name(id, "an agent that was removed").await?,
            None => "an agent that was removed".to_string(),
        };
        self.comment_on_run(
            issue.id,
            AuthorType::Agent,
            Some(&run.agent_id.to_string()),
            &format!("Returned to {to_name}: {}", returned.reason),
            false,
            Some(run.id),
        )
        .await?;
        let status = issue.status_enum();
        if status == IssueStatus::Blocked || status.is_terminal() {
            return Ok(());
        }
        let order = self.status_order(&issue).await?;
        let eligible = returned.to.filter(|to| {
            targets_of(&order, run.agent_id)
                .is_some_and(|targets| targets.iter().any(|target| target.id == *to))
        });
        let Some(to) = eligible else {
            return self
                .block_ineligible_return(&issue, run, &to_name, &returned.reason)
                .await;
        };
        if returned_pairs(&issue).contains(&pair(run.agent_id, to)) {
            return self
                .block_second_return(&issue, run, &to_name, &returned.reason)
                .await;
        }
        self.send_back(&issue, run, to, &to_name).await
    }

    /// The agent the task was returned to has no earlier turn in the status
    /// any more (the document changed, or the agent was removed).
    async fn block_ineligible_return(
        &self,
        issue: &Issue,
        run: &Run,
        to: &str,
        reason: &str,
    ) -> Result<()> {
        let from = self.agent_name(run.agent_id, "An agent").await?;
        self.comment(
            issue.id,
            AuthorType::Server,
            None,
            &format!(
                "{from} returned this task to {to}, but {to} has no earlier turn in {} now. Its reason: {reason}",
                issue.status_enum().title()
            ),
            true,
        )
        .await?;
        self.transition(issue.id, IssueEvent::Blocked).await?;
        Ok(())
    }

    /// The same pair returned the task a second time in this stay: the
    /// returner's reason becomes its question, so a person answers it in the
    /// ordinary way and can name the earlier agent to give it the turn.
    async fn block_second_return(
        &self,
        issue: &Issue,
        run: &Run,
        to: &str,
        reason: &str,
    ) -> Result<()> {
        let from = self.agent_name(run.agent_id, "An agent").await?;
        self.comment(
            issue.id,
            AuthorType::Server,
            None,
            &format!(
                "{from} returned this task to {to} a second time in {}. A task goes back to the same agent once; after that a person decides. {from}'s reason is the question below: name @{to} in your answer to give it the turn again, or tell {from} how to go on.",
                issue.status_enum().title()
            ),
            false,
        )
        .await?;
        self.comment_on_run(
            issue.id,
            AuthorType::Agent,
            Some(&run.agent_id.to_string()),
            reason,
            true,
            Some(run.id),
        )
        .await?;
        self.transition(issue.id, IssueEvent::Blocked).await?;
        Ok(())
    }

    /// Give the earlier agent its turn again. Only it is owed one: agents
    /// between the two that have served stay served, and the returner, never
    /// marked served, follows it.
    async fn send_back(&self, issue: &Issue, run: &Run, to: Uuid, to_name: &str) -> Result<()> {
        let mut pairs = returned_pairs(issue);
        pairs.push(pair(run.agent_id, to));
        IssueService::new(&self.db)
            .set_turn_returns(issue.id, &serde_json::json!(pairs).to_string())
            .await?;
        self.owe_a_turn(issue.id, to).await?;
        let issue = IssueService::new(&self.db).get(issue.id).await?;
        if let Err(error) = Box::pin(self.dispatch_if_agent_owns(&issue)).await {
            self.comment(
                issue.id,
                AuthorType::Server,
                None,
                &format!("the agent the task was returned to could not start: {error}"),
                false,
            )
            .await?;
            return Ok(());
        }
        self.block_if_stalled(issue.id, run.agent_id, to_name).await
    }

    /// The agents the task's status names, in the document's order (not the
    /// possibly turned queue), each once. `any`, `human` and a name nobody
    /// answers to name nobody.
    async fn status_order(&self, issue: &Issue) -> Result<Vec<Agent>> {
        let names = self
            .turn_agents(issue.workspace_id, issue.status_enum())
            .await?;
        let mut order: Vec<Agent> = Vec::new();
        for name in &names {
            let Some(id) = self.agent_for_name(issue.workspace_id, Some(name)).await? else {
                continue;
            };
            if order.iter().any(|agent| agent.id == id) {
                continue;
            }
            if let Some(agent) = AgentService::new(&self.db).find(id).await? {
                order.push(agent);
            }
        }
        Ok(order)
    }

    async fn agent_name(&self, id: Uuid, missing: &str) -> Result<String> {
        Ok(AgentService::new(&self.db)
            .find(id)
            .await?
            .map_or_else(|| missing.to_string(), |agent| agent.name))
    }
}

/// The agents a caller may return the task to: those before its first place
/// in `order`. `None` when the status does not name the caller.
fn targets_of(order: &[Agent], caller: Uuid) -> Option<&[Agent]> {
    order
        .iter()
        .position(|agent| agent.id == caller)
        .map(|place| &order[..place])
}

fn target_names(targets: &[Agent]) -> String {
    if targets.is_empty() {
        return "nobody comes before you".to_string();
    }
    targets
        .iter()
        .map(|agent| agent.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

fn pair(from: Uuid, to: Uuid) -> String {
    format!("{from}>{to}")
}

fn returned_pairs(issue: &Issue) -> Vec<String> {
    serde_json::from_str(&issue.turn_returns).unwrap_or_default()
}

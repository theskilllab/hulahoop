//! Agents and the workflow.

use async_graphql::{Context, Object};
use uuid::Uuid;

use crate::gql::{engine, owner_only};
use crate::model::*;
use crate::services::agents::{AgentChanges, NewAgent};
use crate::services::{AgentService, RunnerJobService, SkillService};
use crate::workflows::WorkflowDoc;

/// Creating and changing agents, what they carry, and the workflow they follow.
#[derive(Default)]
pub(in crate::gql) struct AgentMutations;

#[Object]
impl AgentMutations {
    /// Replace the skills an agent carries.
    async fn set_agent_skills(
        &self,
        ctx: &Context<'_>,
        agent_id: Uuid,
        skill_ids: Vec<Uuid>,
    ) -> async_graphql::Result<Vec<Skill>> {
        owner_only(ctx).await?;
        Ok(SkillService::new(&engine(ctx).db)
            .set_for_agent(agent_id, &skill_ids)
            .await?)
    }

    /// The agent's own instructions, appended to the built-in contract.
    async fn set_agent_instructions(
        &self,
        ctx: &Context<'_>,
        agent_id: Uuid,
        agents_md: String,
    ) -> async_graphql::Result<bool> {
        owner_only(ctx).await?;
        AgentService::new(&engine(ctx).db)
            .set_instructions(agent_id, &agents_md)
            .await?;
        Ok(true)
    }

    /// Save the workflow document. The board follows it immediately.
    async fn set_workflow(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        source: String,
    ) -> async_graphql::Result<WorkflowDoc> {
        owner_only(ctx).await?;
        Ok(engine(ctx).set_workflow(workspace_id, &source).await?)
    }

    async fn create_agent(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        name: String,
        adapter: String,
        model: String,
        // Which connector the agent signs in with; none means automatic.
        connector: Option<String>,
    ) -> async_graphql::Result<Agent> {
        owner_only(ctx).await?;
        let connector = connector.filter(|id| !id.is_empty());
        let agents = AgentService::new(&engine(ctx).db);
        let id = agents
            .create(NewAgent {
                workspace_id,
                name: &name,
                adapter: &adapter,
                model: &model,
                connector: connector.as_deref(),
            })
            .await?
            .id;
        // A new agent starts with the workspace's house rules, while it has any.
        let _ = SkillService::new(&engine(ctx).db)
            .seed_house_rules(workspace_id, Some(id))
            .await;
        // Probe straight away: an agent that has never been used should not make
        // the first task that names it wait for a probe.
        let _ = engine(ctx).probe_everywhere(id).await;
        Ok(agents.get(id).await?)
    }

    /// Remove an agent. Its runs keep their history; a workflow that names it
    /// refuses to dispatch until another agent is chosen.
    async fn delete_agent(&self, ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<bool> {
        owner_only(ctx).await?;
        Ok(AgentService::new(&engine(ctx).db).delete(id).await?)
    }

    async fn update_agent(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
        name: Option<String>,
        adapter: Option<String>,
        model: Option<String>,
        // Which connector the agent signs in with, where its harness offers two.
        connector: Option<String>,
    ) -> async_graphql::Result<Agent> {
        owner_only(ctx).await?;
        let engine = engine(ctx);
        let agents = AgentService::new(&engine.db);
        agents
            .update(
                id,
                AgentChanges {
                    name,
                    adapter,
                    model,
                    connector,
                },
            )
            .await?;
        // A changed adapter or model makes the old probe meaningless: it answered a
        // question about a command line that no longer exists. Ask it again now,
        // so an agent nobody has used yet is ready before work arrives.
        engine.probe_everywhere(id).await?;
        Ok(agents.get(id).await?)
    }

    async fn run_preflight(
        &self,
        ctx: &Context<'_>,
        agent_id: Uuid,
        repo_id: Uuid,
    ) -> async_graphql::Result<bool> {
        owner_only(ctx).await?;
        let agent = AgentService::new(&engine(ctx).db).get(agent_id).await?;
        RunnerJobService::new(&engine(ctx).db)
            .queue(
                repo_id,
                None,
                "preflight",
                serde_json::json!({
                    "agent_id": agent_id,
                    "adapter": agent.adapter,
                    "model": agent.model,
                }),
            )
            .await?;
        Ok(true)
    }
}

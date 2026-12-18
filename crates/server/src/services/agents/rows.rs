//! Stored agent and preflight rows turned into what the service hands out.

use crate::model::{Agent, AgentPreflight};
use crate::services::stored::stored_time;
use anyhow::Result;
use hulahoop_entity::{agent_preflight, agents};

impl TryFrom<agents::Model> for Agent {
    type Error = anyhow::Error;

    fn try_from(row: agents::Model) -> Result<Self> {
        Ok(Agent {
            created_at: stored_time(&row.created_at, "an agent's created_at")?,
            updated_at: stored_time(&row.updated_at, "an agent's updated_at")?,
            id: row.id,
            workspace_id: row.workspace_id,
            name: row.name,
            adapter: row.adapter,
            model: row.model,
            agents_md: row.agents_md,
            connector: row.connector,
        })
    }
}

impl TryFrom<agent_preflight::Model> for AgentPreflight {
    type Error = anyhow::Error;

    fn try_from(row: agent_preflight::Model) -> Result<Self> {
        Ok(AgentPreflight {
            checked_at: stored_time(&row.checked_at, "a preflight's checked_at")?,
            agent_id: row.agent_id,
            repo_id: row.repo_id,
            ok: row.ok != 0,
            detail: row.detail,
        })
    }
}

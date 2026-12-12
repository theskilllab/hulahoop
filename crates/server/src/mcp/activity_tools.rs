//! The person tool for an agent's activity log: the lines the Agents screen's
//! Activity log tab shows, read through the same service.

use super::person_tools::workspace;
use super::tools::{optional, required, Args, Kind, Tool, Type, When, WORKSPACE};
use super::Touched;
use crate::engine::Engine;
use crate::services::{AgentActivityService, AgentService};
use anyhow::{bail, Result};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use uuid::Uuid;

/// The lines one call reads when `limit` is left out.
const DEFAULT_LIMIT: i64 = 50;

pub(super) static TOOLS: &[Tool] = &[Tool {
    name: "read_agent_activity",
    kind: Kind::Person,
    when: When::Always,
    about: "Read what an agent did, newest first: a time and a sentence per step of its turns.",
    params: &[
        required(
            "agent",
            Type::Text,
            "An agent's id or name, from list_agents.",
        ),
        optional(
            "limit",
            Type::Number,
            "How many lines, 50 by default, at most 200.",
        ),
        optional(
            "before",
            Type::Text,
            "A line's at: the lines older than it.",
        ),
        WORKSPACE,
    ],
}];

/// Whether `tool` is one of the person tools here.
pub(super) fn offers(tool: &str) -> bool {
    TOOLS
        .iter()
        .any(|offered| offered.name == tool && offered.kind == Kind::Person)
}

pub(super) async fn call(
    engine: &Engine,
    user: Uuid,
    tool: &str,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    match tool {
        "read_agent_activity" => {
            let workspace = workspace(engine, user, args, touched).await?;
            read(engine, workspace, args).await
        }
        other => bail!("no activity tool {other}"),
    }
}

async fn read(engine: &Engine, workspace: Uuid, args: &Args) -> Result<Value> {
    let agent = agent(engine, workspace, args.given("agent")).await?;
    let before = match args.text("before") {
        Some(at) => Some(DateTime::parse_from_rfc3339(at)?.with_timezone(&Utc)),
        None => None,
    };
    let limit = args.number("limit").unwrap_or(DEFAULT_LIMIT);
    let page = AgentActivityService::new(&engine.db)
        .page(workspace, agent, before, limit)
        .await?;
    let lines: Vec<Value> = page
        .lines
        .into_iter()
        .map(|line| {
            json!({ "at": line.at.to_rfc3339(), "kind": line.kind, "text": line.text,
                    "task": line.issue_key, "run": line.run_id })
        })
        .collect();
    Ok(json!({ "lines": lines, "more": page.more }))
}

/// The agent named by id or name, refused when it is not in `workspace`.
async fn agent(engine: &Engine, workspace: Uuid, given: &str) -> Result<Uuid> {
    let agents = AgentService::new(&engine.db);
    let found = match Uuid::parse_str(given) {
        Ok(id) => agents
            .find(id)
            .await?
            .filter(|agent| agent.workspace_id == workspace)
            .map(|agent| agent.id),
        Err(_) => agents.find_by_name(workspace, given).await?,
    };
    match found {
        Some(id) => Ok(id),
        None => bail!("no such agent {given} in workspace {workspace}"),
    }
}

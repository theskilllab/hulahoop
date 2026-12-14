//! An agent's activity log through GraphQL: the lines the Agents screen's
//! Activity log tab draws, as `read_agent_activity` reads them.

use super::{access, engine};
use crate::services::{ActivityPage, AgentActivityService};
use async_graphql::Context;
use chrono::{DateTime, Utc};
use uuid::Uuid;

/// The lines one call reads when `limit` is left out.
const DEFAULT_LIMIT: i32 = 50;

/// `Query.agentActivity`: one page of the agent's log, newest first.
pub(super) async fn page(
    ctx: &Context<'_>,
    workspace_id: Uuid,
    agent_id: Uuid,
    limit: Option<i32>,
    before: Option<DateTime<Utc>>,
) -> async_graphql::Result<ActivityPage> {
    access::member(ctx, workspace_id).await?;
    let limit = limit.unwrap_or(DEFAULT_LIMIT).into();
    Ok(AgentActivityService::new(&engine(ctx).db)
        .page(workspace_id, agent_id, before, limit)
        .await?)
}

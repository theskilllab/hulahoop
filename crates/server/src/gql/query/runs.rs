//! Runs: what agents did and what it cost.

use async_graphql::{Context, Object};
use uuid::Uuid;

use crate::capacity::RunnerCapacity;
use crate::cost;
use crate::gql::{access, agent_activity, engine, reads};
use crate::model::*;
use crate::services::runs::RunEvent;
use crate::services::{ActivityPage, McpCallService, RunService};

/// Runs and what they leave: events, tool calls, agent activity, runner capacity and cost.
#[derive(Default)]
pub(in crate::gql) struct RunQueries;

#[Object]
impl RunQueries {
    async fn runs(&self, ctx: &Context<'_>, issue_id: Uuid) -> async_graphql::Result<Vec<Run>> {
        access::task(ctx, issue_id).await?;
        Ok(RunService::new(&engine(ctx).db).of_issue(issue_id).await?)
    }

    async fn run(&self, ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<Option<Run>> {
        reads::run(ctx, id).await
    }

    /// What agents and people did through MCP tools on a task or a run,
    /// newest first. At least one of the two ids is required.
    async fn mcp_calls(
        &self,
        ctx: &Context<'_>,
        issue_id: Option<Uuid>,
        run_id: Option<Uuid>,
        #[graphql(default = 100)] limit: i64,
    ) -> async_graphql::Result<Vec<McpCall>> {
        if issue_id.is_none() && run_id.is_none() {
            return Err(async_graphql::Error::new("pass issueId or runId"));
        }
        if let Some(issue_id) = issue_id {
            access::task(ctx, issue_id).await?;
        }
        if let Some(run_id) = run_id {
            access::run(ctx, run_id).await?;
        }
        Ok(McpCallService::new(&engine(ctx).db)
            .list(issue_id, run_id, limit.clamp(1, 1000))
            .await?)
    }

    /// The newest runs across a workspace, so Activity and Cost control read one
    /// query instead of walking every issue.
    async fn recent_runs(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        limit: Option<i32>,
    ) -> async_graphql::Result<Vec<Run>> {
        access::member(ctx, workspace_id).await?;
        let limit = limit.unwrap_or(60).clamp(1, 500);
        Ok(RunService::new(&engine(ctx).db)
            .recent_in_workspace(workspace_id, limit)
            .await?)
    }

    /// One page of an agent's activity log, newest first: a time and a
    /// sentence per step of its turns. Another workspace's agent gives nothing.
    async fn agent_activity(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        agent_id: Uuid,
        limit: Option<i32>,
        before: Option<chrono::DateTime<chrono::Utc>>,
    ) -> async_graphql::Result<ActivityPage> {
        agent_activity::page(ctx, workspace_id, agent_id, limit, before).await
    }

    /// How many runs share the host and the room the runner last reported;
    /// null when no runner has reported in the last thirty seconds.
    async fn runner_capacity(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Option<RunnerCapacity>> {
        Ok(engine(ctx).runner_capacity().await?)
    }

    /// Full workspace period aggregates and completed-task cohorts; never capped
    /// to the Activity feed's most recent 500 runs.
    async fn cost_report(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        period: String,
        agent_id: Option<Uuid>,
        model: Option<String>,
    ) -> async_graphql::Result<async_graphql::Json<serde_json::Value>> {
        access::member(ctx, workspace_id).await?;
        cost::report(
            &engine(ctx).db,
            workspace_id,
            &period,
            agent_id,
            model.as_deref(),
        )
        .await
    }

    /// Live tail of the newest run on an issue, so the desktop can poll without
    /// re-reading the log file.
    async fn run_events(
        &self,
        ctx: &Context<'_>,
        run_id: Uuid,
        after_seq: Option<i64>,
    ) -> async_graphql::Result<Vec<RunEvent>> {
        access::run(ctx, run_id).await?;
        Ok(RunService::new(&engine(ctx).db)
            .events_after(run_id, after_seq.unwrap_or(0))
            .await?)
    }
}

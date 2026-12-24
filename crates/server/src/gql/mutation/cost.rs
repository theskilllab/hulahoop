//! Cost: the workspace's budget and its plans.

use async_graphql::{Context, Object};
use uuid::Uuid;

use crate::cost;
use crate::gql::{engine, owner_only};

/// What the owner sets about cost: the budget, the target and a connector's plan.
#[derive(Default)]
pub(in crate::gql) struct CostMutations;

#[Object]
impl CostMutations {
    async fn save_cost_settings(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        api_budget_usd: Option<f64>,
        success_target_percent: Option<f64>,
    ) -> async_graphql::Result<bool> {
        owner_only(ctx).await?;
        cost::save_settings(
            &engine(ctx).db,
            workspace_id,
            api_budget_usd,
            success_target_percent,
        )
        .await
    }

    async fn save_cost_plan(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        connector_id: String,
        label: String,
        monthly_fee_usd: f64,
        allowance_tokens: Option<i64>,
    ) -> async_graphql::Result<bool> {
        owner_only(ctx).await?;
        cost::save_plan(
            &engine(ctx).db,
            workspace_id,
            &connector_id,
            &label,
            monthly_fee_usd,
            allowance_tokens,
        )
        .await
    }
}

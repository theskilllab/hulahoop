//! What a run used and how it is paid for: its tokens, turns and cost, why
//! it failed, the login it was issued and its billing source.

use super::{update, RunService};
use anyhow::Result;
use hulahoop_entity::prelude::Runs;
use hulahoop_entity::runs::Column;
use sea_orm::sea_query::Expr;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QuerySelect};
use uuid::Uuid;

/// What a run used and cost, worked out when it ends.
pub struct RunMetrics<'a> {
    pub tokens_in: i64,
    pub tokens_out: i64,
    pub cache_read_tokens: Option<i64>,
    pub cache_write_tokens: Option<i64>,
    pub model_turns: Option<i64>,
    pub tool_calls: Option<i64>,
    pub actual_model: Option<&'a str>,
    pub api_equivalent_usd: Option<f64>,
    pub actual_cost_usd: Option<f64>,
    pub cost_source: Option<&'a str>,
    pub failure_category: Option<&'a str>,
}

impl RunService<'_> {
    /// Record what a run used and cost.
    pub async fn record_metrics(&self, id: Uuid, metrics: RunMetrics<'_>) -> Result<()> {
        update(id)
            .col_expr(Column::TokensIn, Expr::val(metrics.tokens_in))
            .col_expr(Column::TokensOut, Expr::val(metrics.tokens_out))
            .col_expr(
                Column::CacheReadTokens,
                Expr::val(metrics.cache_read_tokens),
            )
            .col_expr(
                Column::CacheWriteTokens,
                Expr::val(metrics.cache_write_tokens),
            )
            .col_expr(Column::ModelTurns, Expr::val(metrics.model_turns))
            .col_expr(Column::ToolCalls, Expr::val(metrics.tool_calls))
            .col_expr(Column::ActualModel, Expr::val(metrics.actual_model))
            .col_expr(
                Column::ApiEquivalentUsd,
                Expr::val(metrics.api_equivalent_usd),
            )
            .col_expr(Column::ActualCostUsd, Expr::val(metrics.actual_cost_usd))
            .col_expr(Column::CostSource, Expr::val(metrics.cost_source))
            .col_expr(Column::FailureCategory, Expr::val(metrics.failure_category))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Why a run failed, as last recorded.
    pub async fn failure_category(&self, id: Uuid) -> Result<Option<String>> {
        let category: Option<Option<String>> = Runs::find_by_id(id)
            .select_only()
            .column(Column::FailureCategory)
            .into_tuple()
            .one(&self.db.orm)
            .await?;
        Ok(category.flatten())
    }

    /// Replace why a run failed.
    pub async fn set_failure_category(&self, id: Uuid, category: &str) -> Result<()> {
        update(id)
            .col_expr(Column::FailureCategory, Expr::val(category))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// A run's status and the mark of the login it was last issued. The mark
    /// identifies a login without being one.
    pub async fn issued_login(&self, id: Uuid) -> Result<Option<(String, Option<String>)>> {
        Ok(Runs::find_by_id(id)
            .select_only()
            .column(Column::Status)
            .column(Column::CredentialRefresh)
            .into_tuple()
            .one(&self.db.orm)
            .await?)
    }

    /// Record the mark of the login a run was issued.
    pub async fn set_issued_login(&self, id: Uuid, mark: Option<String>) -> Result<()> {
        update(id)
            .col_expr(Column::CredentialRefresh, Expr::val(mark))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Record how a running run is paid for, once: a run that already has a
    /// billing source keeps it.
    pub async fn set_billing(
        &self,
        id: Uuid,
        billing: &str,
        connector: Option<&str>,
        credential_source: &str,
    ) -> Result<()> {
        update(id)
            .col_expr(Column::BillingSource, Expr::val(billing))
            .col_expr(Column::ConnectorId, Expr::val(connector))
            .col_expr(Column::CredentialSource, Expr::val(credential_source))
            .filter(Column::Status.eq("running"))
            .filter(Column::BillingSource.is_null())
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }
}

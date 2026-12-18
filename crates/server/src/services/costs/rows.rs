//! Report rows and stored plans turned into what the cost service hands out.

use super::{Breakdown, Cohort, DailyModel, DailyProject, ModelCohort, Plan, ProjectSpend, Totals};
use hulahoop_entity::cost_plans::Model as PlanModel;
use sea_orm::{DbErr, FromQueryResult, QueryResult};

/// The sums of `with_totals`, as the database gives them.
#[derive(FromQueryResult)]
pub(super) struct TotalsRow {
    runs: i64,
    succeeded: Option<i64>,
    failed: Option<i64>,
    cancelled: Option<i64>,
    tokens_in: i64,
    tokens_out: i64,
    cache_read: i64,
    cache_write: i64,
    known_cost_runs: i64,
    equivalent_usd: f64,
    known_cash_runs: i64,
    cash_usd: f64,
    active_runs: i64,
    active_minutes: f64,
    known_turn_runs: i64,
    turns: i64,
    known_tool_runs: i64,
    tools: i64,
}

impl From<TotalsRow> for Totals {
    fn from(row: TotalsRow) -> Self {
        // An ungrouped sum over no run is NULL; sqlx read it as 0, and the
        // reports still show 0.
        Totals {
            runs: row.runs,
            succeeded: row.succeeded.unwrap_or(0),
            failed: row.failed.unwrap_or(0),
            cancelled: row.cancelled.unwrap_or(0),
            tokens_in: row.tokens_in,
            tokens_out: row.tokens_out,
            cache_read: row.cache_read,
            cache_write: row.cache_write,
            known_cost_runs: row.known_cost_runs,
            equivalent_usd: row.equivalent_usd,
            known_cash_runs: row.known_cash_runs,
            cash_usd: row.cash_usd,
            active_runs: row.active_runs,
            active_minutes: row.active_minutes,
            known_turn_runs: row.known_turn_runs,
            turns: row.turns,
            known_tool_runs: row.known_tool_runs,
            tools: row.tools,
        }
    }
}

fn totals(res: &QueryResult, pre: &str) -> Result<Totals, DbErr> {
    Ok(TotalsRow::from_query_result(res, pre)?.into())
}

impl FromQueryResult for Breakdown {
    fn from_query_result(res: &QueryResult, pre: &str) -> Result<Self, DbErr> {
        Ok(Self {
            label: res.try_get(pre, "label")?,
            totals: totals(res, pre)?,
        })
    }
}

impl FromQueryResult for DailyModel {
    fn from_query_result(res: &QueryResult, pre: &str) -> Result<Self, DbErr> {
        Ok(Self {
            day: res.try_get(pre, "day")?,
            model: res.try_get(pre, "model")?,
            totals: totals(res, pre)?,
        })
    }
}

impl FromQueryResult for ModelCohort {
    fn from_query_result(res: &QueryResult, pre: &str) -> Result<Self, DbErr> {
        Ok(Self {
            label: res.try_get(pre, "label")?,
            cohort: Cohort::from_query_result(res, pre)?,
        })
    }
}

impl FromQueryResult for ProjectSpend {
    fn from_query_result(res: &QueryResult, pre: &str) -> Result<Self, DbErr> {
        Ok(Self {
            project_id: res.try_get(pre, "project_id")?,
            project: res.try_get(pre, "project")?,
            totals: totals(res, pre)?,
        })
    }
}

impl FromQueryResult for DailyProject {
    fn from_query_result(res: &QueryResult, pre: &str) -> Result<Self, DbErr> {
        Ok(Self {
            day: res.try_get(pre, "day")?,
            project_id: res.try_get(pre, "project_id")?,
            project: res.try_get(pre, "project")?,
            totals: totals(res, pre)?,
        })
    }
}

impl From<PlanModel> for Plan {
    fn from(row: PlanModel) -> Self {
        Plan {
            connector_id: row.connector_id,
            label: row.label,
            monthly_fee_usd: row.monthly_fee_usd,
            allowance_tokens: row.allowance_tokens,
        }
    }
}

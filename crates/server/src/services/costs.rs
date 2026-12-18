//! Cost reports: what runs used and cost, summed over a window of time. All
//! of it is read-only except the budget and the plans a person sets.
//!
//! Run activity is dated by when the run finished. Task effort is dated by
//! when the task merged, and includes the failed runs before the merge.

use crate::db::Db;
use anyhow::Result;
use chrono::Utc;
use hulahoop_entity::prelude::{Agents, CostPlans, CostSettings};
use hulahoop_entity::{agents, cost_plans, cost_settings, issues, runs};
use rows::TotalsRow;
use sea_orm::sea_query::{Expr, ExprTrait, OnConflict, Order};
use sea_orm::ActiveValue::Set;
use sea_orm::{
    ColumnTrait, ConnectionTrait, EntityTrait, FromQueryResult, JoinType, QueryFilter, QueryOrder,
    QuerySelect, RelationTrait,
};
use serde::Serialize;
use terms::{
    date, failed, finished_in, merged_in, model, named, or_else, run, runs_of_tasks, task,
    with_cohort, with_totals,
};
use uuid::Uuid;

mod projects;
mod rows;
mod terms;

pub use projects::{DailyProject, ProjectSpend};

/// Which runs a report counts: a workspace's, finished (or for task effort,
/// merged) from `start` up to `end` in Unix seconds, by one agent and on one
/// model when those are named.
#[derive(Clone, Copy)]
pub struct Scope<'a> {
    pub workspace_id: Uuid,
    pub start: i64,
    pub end: i64,
    pub agent_id: Option<Uuid>,
    pub model: Option<&'a str>,
}

/// What a breakdown groups runs by.
#[derive(Clone, Copy, PartialEq)]
pub enum By {
    Day,
    Agent,
    Model,
    /// Failed and timed-out runs only, by why they failed.
    FailureReason,
    Connector,
}

impl By {
    fn expression(self) -> Expr {
        match self {
            By::Day => date(run(runs::Column::FinishedAt)),
            By::Agent => or_else(Expr::col((Agents, agents::Column::Name)), "unknown"),
            By::Model => model(),
            By::FailureReason => or_else(run(runs::Column::FailureCategory), "uncategorized"),
            By::Connector => or_else(run(runs::Column::ConnectorId), "unknown"),
        }
    }
}

/// A subscription or API plan a person recorded for a connector.
#[derive(Debug)]
pub struct Plan {
    pub connector_id: String,
    pub label: String,
    pub monthly_fee_usd: f64,
    pub allowance_tokens: Option<i64>,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Totals {
    pub runs: i64,
    pub succeeded: i64,
    pub failed: i64,
    pub cancelled: i64,
    pub tokens_in: i64,
    pub tokens_out: i64,
    pub cache_read: i64,
    pub cache_write: i64,
    pub known_cost_runs: i64,
    pub equivalent_usd: f64,
    pub known_cash_runs: i64,
    pub cash_usd: f64,
    pub active_runs: i64,
    pub active_minutes: f64,
    pub known_turn_runs: i64,
    pub turns: i64,
    pub known_tool_runs: i64,
    pub tools: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Breakdown {
    pub label: String,
    #[serde(flatten)]
    pub totals: Totals,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyModel {
    pub day: String,
    pub model: String,
    #[serde(flatten)]
    pub totals: Totals,
}

#[derive(Debug, Default, FromQueryResult, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Cohort {
    pub tasks: i64,
    pub runs: i64,
    pub failed_runs: i64,
    pub succeeded_runs: i64,
    pub tokens_in: i64,
    pub tokens_out: i64,
    pub active_runs: i64,
    pub active_minutes: f64,
    pub known_cost_runs: i64,
    pub equivalent_usd: f64,
    pub known_turn_runs: i64,
    pub turns: i64,
    pub known_tool_runs: i64,
    pub tools: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCohort {
    pub label: String,
    #[serde(flatten)]
    pub cohort: Cohort,
}

/// An agent and a model it has run with, so each filter can offer only what
/// goes with the other.
#[derive(Debug, FromQueryResult, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pair {
    pub agent_id: Uuid,
    pub model: String,
}

#[derive(Debug, FromQueryResult, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub id: Uuid,
    pub issue_id: Uuid,
    pub issue_key: String,
    pub issue_title: String,
    pub agent: String,
    pub model: String,
    pub reason: String,
    pub finished_at: String,
    pub api_equivalent_usd: Option<f64>,
}

/// Reads of what runs cost, and the budget and plans. It holds the database.
pub struct CostService<'a> {
    db: &'a Db,
}

impl<'a> CostService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// The sums over every run in scope.
    pub async fn totals(&self, scope: Scope<'_>) -> Result<Totals> {
        let row = with_totals(runs_of_tasks())
            .filter(finished_in(scope))
            .into_model::<TotalsRow>()
            .one(&self.db.orm)
            .await?;
        Ok(row.map(Totals::from).unwrap_or_default())
    }

    /// The same sums per group, dearest first.
    pub async fn breakdown(&self, scope: Scope<'_>, by: By) -> Result<Vec<Breakdown>> {
        let dimension = by.expression();
        let mut runs = with_totals(
            runs_of_tasks()
                .join(JoinType::LeftJoin, runs::Relation::Agents.def())
                .expr_as(dimension.clone(), "label"),
        )
        .filter(finished_in(scope));
        if by == By::FailureReason {
            runs = runs.filter(failed());
        }
        Ok(runs
            .group_by(dimension)
            .order_by(named("equivalent_usd"), Order::Desc)
            .order_by(named("runs"), Order::Desc)
            .into_model::<Breakdown>()
            .all(&self.db.orm)
            .await?)
    }

    /// The sums per day and model, in date order.
    pub async fn daily_models(&self, scope: Scope<'_>) -> Result<Vec<DailyModel>> {
        let runs = runs_of_tasks()
            .expr_as(date(run(runs::Column::FinishedAt)), "day")
            .expr_as(model(), "model");
        Ok(with_totals(runs)
            .filter(finished_in(scope))
            .group_by(named("day"))
            .group_by(named("model"))
            .order_by(named("day"), Order::Asc)
            .order_by(named("model"), Order::Asc)
            .into_model::<DailyModel>()
            .all(&self.db.orm)
            .await?)
    }

    /// What the tasks merged in scope took.
    pub async fn cohort(&self, scope: Scope<'_>) -> Result<Cohort> {
        let row = with_cohort(runs_of_tasks())
            .filter(merged_in(scope))
            .into_model::<Cohort>()
            .one(&self.db.orm)
            .await?;
        Ok(row.unwrap_or_default())
    }

    /// The same cohort split by model: what each model spent on the merged
    /// tasks it worked on.
    pub async fn model_cohorts(&self, scope: Scope<'_>) -> Result<Vec<ModelCohort>> {
        Ok(with_cohort(runs_of_tasks().expr_as(model(), "label"))
            .filter(merged_in(scope))
            .group_by(named("label"))
            .order_by(named("label"), Order::Asc)
            .into_model::<ModelCohort>()
            .all(&self.db.orm)
            .await?)
    }

    /// Every agent and model that have finished a run together in a workspace.
    pub async fn pairs(&self, workspace_id: Uuid) -> Result<Vec<Pair>> {
        Ok(runs_of_tasks()
            .distinct()
            .column(runs::Column::AgentId)
            .expr_as(model(), "model")
            .filter(task(issues::Column::WorkspaceId).eq(workspace_id))
            .filter(run(runs::Column::AgentId).is_not_null())
            .filter(run(runs::Column::FinishedAt).is_not_null())
            .order_by(named("model"), Order::Asc)
            .into_model::<Pair>()
            .all(&self.db.orm)
            .await?)
    }

    /// How many open tasks had a failed or timed-out run in scope: not merged
    /// and not abandoned.
    pub async fn unsuccessful_tasks(&self, scope: Scope<'_>) -> Result<i64> {
        let count = runs_of_tasks()
            .expr(task(issues::Column::Id).count_distinct())
            .filter(finished_in(scope))
            .filter(task(issues::Column::MergedAt).is_null())
            .filter(task(issues::Column::AbandonReason).is_null())
            .filter(failed())
            .into_tuple::<i64>()
            .one(&self.db.orm)
            .await?;
        Ok(count.unwrap_or(0))
    }

    /// The newest `limit` failed or timed-out runs in scope. A negative limit
    /// leaves the list whole, as SQLite's `limit -1` did.
    pub async fn failures(&self, scope: Scope<'_>, limit: i64) -> Result<Vec<Failure>> {
        Ok(runs_of_tasks()
            .join(JoinType::LeftJoin, runs::Relation::Agents.def())
            .column(runs::Column::Id)
            .column_as(issues::Column::Id, "issue_id")
            .column(issues::Column::IssueKey)
            .column_as(issues::Column::Title, "issue_title")
            .expr_as(By::Agent.expression(), "agent")
            .expr_as(model(), "model")
            .expr_as(By::FailureReason.expression(), "reason")
            .column(runs::Column::FinishedAt)
            .column(runs::Column::ApiEquivalentUsd)
            .filter(finished_in(scope))
            .filter(failed())
            .order_by(run(runs::Column::FinishedAt), Order::Desc)
            .limit(u64::try_from(limit).ok())
            .into_model::<Failure>()
            .all(&self.db.orm)
            .await?)
    }

    /// A workspace's monthly API budget in dollars and its success target in
    /// percent. `None` when neither was ever set.
    pub async fn settings(&self, workspace_id: Uuid) -> Result<Option<(Option<f64>, Option<f64>)>> {
        let row = CostSettings::find_by_id(workspace_id)
            .one(&self.db.orm)
            .await?;
        Ok(row.map(|row| (row.api_budget_usd, row.success_target_percent)))
    }

    /// Set a workspace's budget and success target, replacing both.
    pub async fn save_settings(
        &self,
        workspace_id: Uuid,
        budget: Option<f64>,
        target: Option<f64>,
    ) -> Result<()> {
        let row = cost_settings::ActiveModel {
            workspace_id: Set(workspace_id),
            api_budget_usd: Set(budget),
            success_target_percent: Set(target),
            updated_at: Set(Utc::now().to_rfc3339()),
        };
        let replace = OnConflict::column(cost_settings::Column::WorkspaceId)
            .update_columns([
                cost_settings::Column::ApiBudgetUsd,
                cost_settings::Column::SuccessTargetPercent,
                cost_settings::Column::UpdatedAt,
            ])
            .to_owned();
        CostSettings::insert(row)
            .on_conflict(replace)
            .exec_without_returning(&self.db.orm)
            .await?;
        Ok(())
    }

    /// A workspace's plans, by label.
    pub async fn plans(&self, workspace_id: Uuid) -> Result<Vec<Plan>> {
        let rows = CostPlans::find()
            .filter(cost_plans::Column::WorkspaceId.eq(workspace_id))
            .order_by_asc(cost_plans::Column::Label)
            .all(&self.db.orm)
            .await?;
        Ok(rows.into_iter().map(Plan::from).collect())
    }

    /// Record a connector's plan, replacing the one it had.
    pub async fn save_plan(
        &self,
        workspace_id: Uuid,
        connector: &str,
        label: &str,
        fee: f64,
        allowance: Option<i64>,
    ) -> Result<()> {
        let row = plan_row(workspace_id, connector, label, fee, allowance);
        let replace = plan_conflict()
            .update_column(cost_plans::Column::AllowanceTokens)
            .to_owned();
        CostPlans::insert(row)
            .on_conflict(replace)
            .exec_without_returning(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Set the label and fee of a connector's plan, inside the transaction
    /// that chooses the plan. An allowance a person recorded is kept.
    pub async fn save_plan_fee_in<C: ConnectionTrait>(
        connection: &C,
        workspace_id: Uuid,
        connector: &str,
        label: &str,
        fee: f64,
    ) -> Result<()> {
        CostPlans::insert(plan_row(workspace_id, connector, label, fee, None))
            .on_conflict(plan_conflict())
            .exec_without_returning(connection)
            .await?;
        Ok(())
    }
}

fn plan_row(
    workspace_id: Uuid,
    connector: &str,
    label: &str,
    fee: f64,
    allowance: Option<i64>,
) -> cost_plans::ActiveModel {
    cost_plans::ActiveModel {
        workspace_id: Set(workspace_id),
        connector_id: Set(connector.to_owned()),
        label: Set(label.to_owned()),
        monthly_fee_usd: Set(fee),
        allowance_tokens: Set(allowance),
    }
}

/// A plan replaces the label and fee of the connector's plan it meets.
fn plan_conflict() -> OnConflict {
    OnConflict::columns([
        cost_plans::Column::WorkspaceId,
        cost_plans::Column::ConnectorId,
    ])
    .update_columns([cost_plans::Column::Label, cost_plans::Column::MonthlyFeeUsd])
    .to_owned()
}

#[cfg(test)]
mod tests;

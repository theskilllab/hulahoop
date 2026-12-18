//! Cost reports: what runs used and cost, summed over a window of time. All
//! of it is read-only except the budget and the plans a person sets.
//!
//! Run activity is dated by when the run finished. Task effort is dated by
//! when the task merged, and includes the failed runs before the merge.

use crate::db::Db;
use anyhow::Result;
use chrono::Utc;
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use serde::Serialize;
use sqlx::sqlite::SqliteRow;
use sqlx::{AssertSqlSafe, FromRow, Row};
use uuid::Uuid;

mod projects;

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
    fn expression(self) -> &'static str {
        match self {
            By::Day => "date(r.finished_at)",
            By::Agent => "coalesce(a.name, 'unknown')",
            By::Model => MODEL,
            By::FailureReason => "coalesce(r.failure_category, 'uncategorized')",
            By::Connector => "coalesce(r.connector_id, 'unknown')",
        }
    }
}

/// A subscription or API plan a person recorded for a connector.
#[derive(Debug, FromRow)]
pub struct Plan {
    pub connector_id: String,
    pub label: String,
    pub monthly_fee_usd: f64,
    pub allowance_tokens: Option<i64>,
}

#[derive(Debug, Default, FromRow, Serialize)]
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

/// The model a run is counted under: the name the run reported. A run that died
/// before its model answered reported none, and its agent may name the model by
/// a short alias (`sonnet`), so it takes the name other runs with the same
/// setting reported most often. Only when none ever did does the setting stand.
const MODEL: &str = "coalesce(r.actual_model, (select named.actual_model from runs named
 where named.model = r.model and named.actual_model is not null
 group by named.actual_model order by count(*) desc, named.actual_model limit 1), r.model)";

/// Fills `{MODEL}` in a query that is not built with `format!`.
fn named(sql: &str) -> String {
    sql.replace("{MODEL}", MODEL)
}

const TOTALS: &str = "count(*) as runs,
 sum(case when r.status = 'succeeded' then 1 else 0 end) as succeeded,
 sum(case when r.status in ('failed', 'timed_out') then 1 else 0 end) as failed,
 sum(case when r.status = 'cancelled' then 1 else 0 end) as cancelled,
 coalesce(sum(r.tokens_in),0) as tokens_in, coalesce(sum(r.tokens_out),0) as tokens_out,
 coalesce(sum(r.cache_read_tokens),0) as cache_read,
 coalesce(sum(r.cache_write_tokens),0) as cache_write,
 count(r.api_equivalent_usd) as known_cost_runs,
 coalesce(sum(r.api_equivalent_usd),0.0) as equivalent_usd,
 count(r.actual_cost_usd) as known_cash_runs,
 coalesce(sum(r.actual_cost_usd),0.0) as cash_usd,
 count(case when r.started_at is not null and r.finished_at is not null then 1 end) as active_runs,
 coalesce(sum(case when r.started_at is not null and r.finished_at is not null
   then max(0.0,(julianday(r.finished_at)-julianday(r.started_at))*1440) end),0.0) as active_minutes,
 count(r.model_turns) as known_turn_runs, coalesce(sum(r.model_turns),0) as turns,
 count(r.tool_calls) as known_tool_runs, coalesce(sum(r.tool_calls),0) as tools";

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

impl<'r> FromRow<'r, SqliteRow> for Breakdown {
    fn from_row(row: &'r SqliteRow) -> sqlx::Result<Self> {
        Ok(Self {
            label: row.try_get("label")?,
            totals: Totals::from_row(row)?,
        })
    }
}

impl<'r> FromRow<'r, SqliteRow> for DailyModel {
    fn from_row(row: &'r SqliteRow) -> sqlx::Result<Self> {
        Ok(Self {
            day: row.try_get("day")?,
            model: row.try_get("model")?,
            totals: Totals::from_row(row)?,
        })
    }
}

#[derive(Debug, Default, FromRow, Serialize)]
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

impl<'r> FromRow<'r, SqliteRow> for ModelCohort {
    fn from_row(row: &'r SqliteRow) -> sqlx::Result<Self> {
        Ok(Self {
            label: row.try_get("label")?,
            cohort: Cohort::from_row(row)?,
        })
    }
}

/// An agent and a model it has run with, so each filter can offer only what
/// goes with the other.
#[derive(Debug, FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pair {
    pub agent_id: Uuid,
    pub model: String,
}

#[derive(Debug, FromRow, Serialize)]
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

/// The runs behind tasks merged in the window. Only the runs that match the
/// agent and model count, so choosing an agent shows that agent's share of each
/// task; a task none of them touched is left out. Runs after the merge are not
/// part of the task.
const COHORT: &str = "count(distinct i.id) as tasks, count(r.id) as runs,
 coalesce(sum(case when r.status in ('failed', 'timed_out') then 1 else 0 end),0) as failed_runs,
 coalesce(sum(case when r.status = 'succeeded' then 1 else 0 end),0) as succeeded_runs,
 coalesce(sum(r.tokens_in),0) as tokens_in, coalesce(sum(r.tokens_out),0) as tokens_out,
 count(case when r.started_at is not null then 1 end) as active_runs,
 coalesce(sum(case when r.started_at is not null
   then max(0.0,(julianday(r.finished_at)-julianday(r.started_at))*1440) end),0.0) as active_minutes,
 count(r.api_equivalent_usd) as known_cost_runs,
 coalesce(sum(r.api_equivalent_usd),0.0) as equivalent_usd,
 count(r.model_turns) as known_turn_runs, coalesce(sum(r.model_turns),0) as turns,
 count(r.tool_calls) as known_tool_runs, coalesce(sum(r.tool_calls),0) as tools
 from issues i join runs r on r.issue_id = i.id
   and r.finished_at is not null and julianday(r.finished_at) <= julianday(i.merged_at)
 where i.workspace_id = ? and i.merged_at is not null
   and unixepoch(i.merged_at) >= ? and unixepoch(i.merged_at) < ?
   and (? is null or r.agent_id = ?) and (? is null or {MODEL} = ?)";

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
        let sql = format!(
            "select {TOTALS} from runs r join issues i on i.id = r.issue_id
        where i.workspace_id = ? and unixepoch(r.finished_at) >= ? and unixepoch(r.finished_at) < ?
        and (? is null or r.agent_id = ?) and (? is null or {MODEL} = ?)"
        );
        Ok(sqlx::query_as(AssertSqlSafe(sql))
            .bind(scope.workspace_id)
            .bind(scope.start)
            .bind(scope.end)
            .bind(scope.agent_id)
            .bind(scope.agent_id)
            .bind(scope.model)
            .bind(scope.model)
            .fetch_one(&self.db.pool)
            .await?)
    }

    /// The same sums per group, dearest first.
    pub async fn breakdown(&self, scope: Scope<'_>, by: By) -> Result<Vec<Breakdown>> {
        let dimension = by.expression();
        let status = if by == By::FailureReason {
            "and r.status in ('failed', 'timed_out')"
        } else {
            ""
        };
        let sql = format!("select {dimension} as label, {TOTALS} from runs r join issues i on i.id = r.issue_id left join agents a on a.id = r.agent_id
        where i.workspace_id = ? and unixepoch(r.finished_at) >= ? and unixepoch(r.finished_at) < ?
        and (? is null or r.agent_id = ?) and (? is null or {MODEL} = ?) {status}
        group by {dimension} order by equivalent_usd desc, runs desc");
        Ok(sqlx::query_as(AssertSqlSafe(sql))
            .bind(scope.workspace_id)
            .bind(scope.start)
            .bind(scope.end)
            .bind(scope.agent_id)
            .bind(scope.agent_id)
            .bind(scope.model)
            .bind(scope.model)
            .fetch_all(&self.db.pool)
            .await?)
    }

    /// The sums per day and model, in date order.
    pub async fn daily_models(&self, scope: Scope<'_>) -> Result<Vec<DailyModel>> {
        Ok(sqlx::query_as(AssertSqlSafe(format!(
            "select date(r.finished_at) as day, {MODEL} as model, {TOTALS}
        from runs r join issues i on i.id = r.issue_id where i.workspace_id = ?
        and unixepoch(r.finished_at) >= ? and unixepoch(r.finished_at) < ?
        and (? is null or r.agent_id = ?) and (? is null or {MODEL} = ?)
        group by day, model order by day, model"
        )))
        .bind(scope.workspace_id)
        .bind(scope.start)
        .bind(scope.end)
        .bind(scope.agent_id)
        .bind(scope.agent_id)
        .bind(scope.model)
        .bind(scope.model)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// What the tasks merged in scope took.
    pub async fn cohort(&self, scope: Scope<'_>) -> Result<Cohort> {
        Ok(
            sqlx::query_as(AssertSqlSafe(named(&format!("select {COHORT}"))))
                .bind(scope.workspace_id)
                .bind(scope.start)
                .bind(scope.end)
                .bind(scope.agent_id)
                .bind(scope.agent_id)
                .bind(scope.model)
                .bind(scope.model)
                .fetch_one(&self.db.pool)
                .await?,
        )
    }

    /// The same cohort split by model: what each model spent on the merged
    /// tasks it worked on.
    pub async fn model_cohorts(&self, scope: Scope<'_>) -> Result<Vec<ModelCohort>> {
        Ok(sqlx::query_as(AssertSqlSafe(named(&format!(
            "select {MODEL} as label, {COHORT} group by label order by label"
        ))))
        .bind(scope.workspace_id)
        .bind(scope.start)
        .bind(scope.end)
        .bind(scope.agent_id)
        .bind(scope.agent_id)
        .bind(scope.model)
        .bind(scope.model)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// Every agent and model that have finished a run together in a workspace.
    pub async fn pairs(&self, workspace_id: Uuid) -> Result<Vec<Pair>> {
        Ok(sqlx::query_as(AssertSqlSafe(named(
            "select distinct r.agent_id, {MODEL} as model
        from runs r join issues i on i.id = r.issue_id
        where i.workspace_id = ? and r.agent_id is not null and r.finished_at is not null
        order by model",
        )))
        .bind(workspace_id)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// How many open tasks had a failed or timed-out run in scope: not merged
    /// and not abandoned.
    pub async fn unsuccessful_tasks(&self, scope: Scope<'_>) -> Result<i64> {
        Ok(sqlx::query_scalar(AssertSqlSafe(named(
            "select count(distinct i.id) from issues i join runs r on r.issue_id = i.id
        where i.workspace_id = ? and i.merged_at is null and i.abandon_reason is null and r.status in ('failed', 'timed_out')
        and unixepoch(r.finished_at) >= ? and unixepoch(r.finished_at) < ?
        and (? is null or r.agent_id = ?) and (? is null or {MODEL} = ?)",
        )))
        .bind(scope.workspace_id)
        .bind(scope.start)
        .bind(scope.end)
        .bind(scope.agent_id)
        .bind(scope.agent_id)
        .bind(scope.model)
        .bind(scope.model)
        .fetch_one(&self.db.pool)
        .await?)
    }

    /// The newest `limit` failed or timed-out runs in scope.
    pub async fn failures(&self, scope: Scope<'_>, limit: i64) -> Result<Vec<Failure>> {
        Ok(sqlx::query_as(AssertSqlSafe(named(
            "select r.id, i.id as issue_id,
        i.issue_key, i.title as issue_title,
        coalesce(a.name,'unknown') as agent, {MODEL} as model, coalesce(r.failure_category,'uncategorized') as reason,
        r.finished_at, r.api_equivalent_usd
        from runs r join issues i on i.id = r.issue_id
        left join agents a on a.id = r.agent_id
        where i.workspace_id = ? and r.status in ('failed', 'timed_out')
        and unixepoch(r.finished_at) >= ? and unixepoch(r.finished_at) < ?
        and (? is null or r.agent_id = ?) and (? is null or {MODEL} = ?)
        order by r.finished_at desc limit ?",
        )))
        .bind(scope.workspace_id)
        .bind(scope.start)
        .bind(scope.end)
        .bind(scope.agent_id)
        .bind(scope.agent_id)
        .bind(scope.model)
        .bind(scope.model)
        .bind(limit)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// A workspace's monthly API budget in dollars and its success target in
    /// percent. `None` when neither was ever set.
    pub async fn settings(&self, workspace_id: Uuid) -> Result<Option<(Option<f64>, Option<f64>)>> {
        Ok(sqlx::query_as(
            "select api_budget_usd, success_target_percent from cost_settings where workspace_id = ?",
        )
        .bind(workspace_id)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// Set a workspace's budget and success target, replacing both.
    pub async fn save_settings(
        &self,
        workspace_id: Uuid,
        budget: Option<f64>,
        target: Option<f64>,
    ) -> Result<()> {
        sqlx::query(
            "insert into cost_settings (workspace_id,api_budget_usd,success_target_percent,updated_at)
        values (?,?,?,?) on conflict(workspace_id) do update set api_budget_usd=excluded.api_budget_usd,
        success_target_percent=excluded.success_target_percent, updated_at=excluded.updated_at",
        )
        .bind(workspace_id)
        .bind(budget)
        .bind(target)
        .bind(Utc::now().to_rfc3339())
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// A workspace's plans, by label.
    pub async fn plans(&self, workspace_id: Uuid) -> Result<Vec<Plan>> {
        Ok(sqlx::query_as::<_, Plan>(
            "select connector_id, label, monthly_fee_usd, allowance_tokens from cost_plans where workspace_id = ? order by label",
        )
        .bind(workspace_id)
        .fetch_all(&self.db.pool)
        .await?)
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
        sqlx::query(
            "insert into cost_plans (workspace_id,connector_id,label,monthly_fee_usd,allowance_tokens)
        values (?,?,?,?,?) on conflict(workspace_id,connector_id) do update set
        label=excluded.label, monthly_fee_usd=excluded.monthly_fee_usd, allowance_tokens=excluded.allowance_tokens",
        )
        .bind(workspace_id)
        .bind(connector)
        .bind(label)
        .bind(fee)
        .bind(allowance)
        .execute(&self.db.pool)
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
        let statement = Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "insert into cost_plans (workspace_id, connector_id, label, monthly_fee_usd, allowance_tokens)
             values (?, ?, ?, ?, null)
             on conflict(workspace_id, connector_id) do update set
                 label = excluded.label, monthly_fee_usd = excluded.monthly_fee_usd",
            [workspace_id.into(), connector.into(), label.into(), fee.into()],
        );
        // Raw until costs move (HUL-44 sub-task 9): the opener is on SeaORM, the rest of this file is not.
        connection.execute_raw(statement).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;

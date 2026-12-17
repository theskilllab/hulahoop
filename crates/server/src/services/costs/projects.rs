//! The same sums split by project, so a report can say where the money went.
//! A run counts under its task's project; a task with no project is its own
//! row, with no id and an empty name.

use super::{CostService, Scope, Totals, MODEL, TOTALS};
use anyhow::Result;
use serde::Serialize;
use sqlx::sqlite::SqliteRow;
use sqlx::{AssertSqlSafe, FromRow, Row};
use uuid::Uuid;

/// What one project's runs used and cost.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSpend {
    pub project_id: Option<Uuid>,
    pub project: String,
    #[serde(flatten)]
    pub totals: Totals,
}

/// What one project's runs used and cost on one UTC day.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyProject {
    pub day: String,
    pub project_id: Option<Uuid>,
    pub project: String,
    #[serde(flatten)]
    pub totals: Totals,
}

impl<'r> FromRow<'r, SqliteRow> for ProjectSpend {
    fn from_row(row: &'r SqliteRow) -> sqlx::Result<Self> {
        Ok(Self {
            project_id: row.try_get("project_id")?,
            project: row.try_get("project")?,
            totals: Totals::from_row(row)?,
        })
    }
}

impl<'r> FromRow<'r, SqliteRow> for DailyProject {
    fn from_row(row: &'r SqliteRow) -> sqlx::Result<Self> {
        Ok(Self {
            day: row.try_get("day")?,
            project_id: row.try_get("project_id")?,
            project: row.try_get("project")?,
            totals: Totals::from_row(row)?,
        })
    }
}

/// The runs `totals` counts, with each run's project beside it.
fn runs_in_scope() -> String {
    format!(
        "from runs r join issues i on i.id = r.issue_id left join projects p on p.id = i.project_id
        where i.workspace_id = ? and unixepoch(r.finished_at) >= ? and unixepoch(r.finished_at) < ?
        and (? is null or r.agent_id = ?) and (? is null or {MODEL} = ?)"
    )
}

impl CostService<'_> {
    /// The sums per project, by project name.
    pub async fn projects(&self, scope: Scope<'_>) -> Result<Vec<ProjectSpend>> {
        let sql = format!(
            "select i.project_id as project_id, coalesce(p.name, '') as project, {TOTALS}
            {} group by i.project_id order by project, project_id",
            runs_in_scope()
        );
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

    /// The sums per day and project, in date order.
    pub async fn daily_projects(&self, scope: Scope<'_>) -> Result<Vec<DailyProject>> {
        let sql = format!(
            "select date(r.finished_at) as day, i.project_id as project_id,
            coalesce(p.name, '') as project, {TOTALS}
            {} group by day, i.project_id order by day, project, project_id",
            runs_in_scope()
        );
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
}

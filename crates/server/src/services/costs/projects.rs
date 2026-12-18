//! The same sums split by project, so a report can say where the money went.
//! A run counts under its task's project; a task with no project is its own
//! row, with no id and an empty name.

use super::terms::{date, finished_in, named, or_else, runs_of_tasks, with_totals};
use super::{CostService, Scope, Totals};
use anyhow::Result;
use hulahoop_entity::prelude::{Issues, Projects, Runs};
use hulahoop_entity::{issues, projects, runs};
use sea_orm::sea_query::{Expr, Order};
use sea_orm::{JoinType, QueryFilter, QueryOrder, QuerySelect, RelationTrait, Select};
use serde::Serialize;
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

/// The scope's runs with their task's project, named as the reports read it.
fn by_project(runs: Select<Runs>) -> Select<Runs> {
    runs.join(JoinType::LeftJoin, issues::Relation::Projects.def())
        .expr_as(Expr::col((Issues, issues::Column::ProjectId)), "project_id")
        .expr_as(
            or_else(Expr::col((Projects, projects::Column::Name)), ""),
            "project",
        )
}

impl CostService<'_> {
    /// The sums per project, by project name.
    pub async fn projects(&self, scope: Scope<'_>) -> Result<Vec<ProjectSpend>> {
        Ok(with_totals(by_project(runs_of_tasks()))
            .filter(finished_in(scope))
            .group_by(Expr::col((Issues, issues::Column::ProjectId)))
            .order_by(named("project"), Order::Asc)
            .order_by(named("project_id"), Order::Asc)
            .into_model::<ProjectSpend>()
            .all(&self.db.orm)
            .await?)
    }

    /// The sums per day and project, in date order.
    pub async fn daily_projects(&self, scope: Scope<'_>) -> Result<Vec<DailyProject>> {
        let day = runs_of_tasks().expr_as(date(Expr::col((Runs, runs::Column::FinishedAt))), "day");
        Ok(with_totals(by_project(day))
            .filter(finished_in(scope))
            .group_by(named("day"))
            .group_by(Expr::col((Issues, issues::Column::ProjectId)))
            .order_by(named("day"), Order::Asc)
            .order_by(named("project"), Order::Asc)
            .order_by(named("project_id"), Order::Asc)
            .into_model::<DailyProject>()
            .all(&self.db.orm)
            .await?)
    }
}

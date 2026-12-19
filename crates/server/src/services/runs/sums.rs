//! Sums over a task's runs: how many, how many failed, what they used and
//! cost, and the minutes they were active.

use super::rows::julianday;
use super::RunService;
use anyhow::{anyhow, Result};
use hulahoop_entity::prelude::Runs;
use hulahoop_entity::runs::Column;
use sea_orm::sea_query::{Asterisk, Expr, ExprTrait, Func};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QuerySelect, Select};
use uuid::Uuid;

/// Sums over a task's runs: how many, how many failed, model turns, tool
/// calls, tokens in and out together, the API-equivalent cost in dollars,
/// and the minutes finished runs were active.
pub type Sums = (i64, i64, i64, i64, i64, f64, f64);

/// A task's id followed by its [`Sums`], as one row of a grouped query.
type SumsRow = (Uuid, i64, i64, i64, i64, i64, f64, f64);

/// The columns of [`Sums`], in its order. A run that never reported a metric
/// adds nothing.
fn sums() -> [Expr; 7] {
    let both_times = Expr::col(Column::StartedAt)
        .is_not_null()
        .and(Expr::col(Column::FinishedAt).is_not_null());
    let minutes = julianday(Expr::col(Column::FinishedAt))
        .sub(julianday(Expr::col(Column::StartedAt)))
        .mul(1440.0_f64);
    [
        Expr::col(Asterisk).count(),
        or_else(Expr::col(Column::Status).eq("failed").sum(), 0),
        or_else(Expr::col(Column::ModelTurns).sum(), 0),
        or_else(Expr::col(Column::ToolCalls).sum(), 0),
        or_else(
            Expr::col(Column::TokensIn)
                .add(Expr::col(Column::TokensOut))
                .sum(),
            0,
        ),
        or_else(Expr::col(Column::ApiEquivalentUsd).sum(), 0.0_f64),
        or_else(Expr::expr(Expr::case(both_times, minutes)).sum(), 0.0_f64),
    ]
}

/// `value`, or `fallback` when it is null.
fn or_else(value: Expr, fallback: impl Into<Expr>) -> Expr {
    Func::coalesce([value, fallback.into()]).into()
}

/// `select` with the columns of [`Sums`] after what it already selects.
fn with_sums(select: Select<Runs>) -> Select<Runs> {
    sums()
        .into_iter()
        .fold(select, |select, sum| select.expr(sum))
}

impl RunService<'_> {
    /// The sums over a task's runs. A run that never reported a metric adds
    /// nothing.
    pub async fn sums_of_issue(&self, issue_id: Uuid) -> Result<Sums> {
        let sums = with_sums(Runs::find().select_only())
            .filter(Column::IssueId.eq(issue_id))
            .into_tuple()
            .one(&self.db.orm)
            .await?;
        sums.ok_or_else(|| anyhow!("a sum over runs gave no row"))
    }

    /// The sums over the runs of each of `ids` that has any, in one query. A
    /// task without runs has no entry.
    pub async fn sums_by_issue(&self, ids: &[Uuid]) -> Result<Vec<(Uuid, Sums)>> {
        if ids.is_empty() {
            return Ok(vec![]);
        }
        let rows: Vec<SumsRow> = with_sums(Runs::find().select_only().column(Column::IssueId))
            .filter(Column::IssueId.is_in(ids.iter().copied()))
            .group_by(Column::IssueId)
            .into_tuple()
            .all(&self.db.orm)
            .await?;
        Ok(rows
            .into_iter()
            .map(|(id, a, b, c, d, e, f, g)| (id, (a, b, c, d, e, f, g)))
            .collect())
    }
}

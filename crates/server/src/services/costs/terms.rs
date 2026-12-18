//! The pieces every cost report is built from: the sums, the scope's
//! filters and the model a run counts under.

use super::Scope;
use hulahoop_entity::prelude::{Issues, Runs};
use hulahoop_entity::{issues, runs};
use sea_orm::sea_query::{Alias, Asterisk, Expr, ExprTrait, Func, Order, Query};
use sea_orm::{Condition, EntityTrait, JoinType, QuerySelect, RelationTrait, Select};

pub(super) fn run(column: runs::Column) -> Expr {
    Expr::col((Runs, column))
}

pub(super) fn task(column: issues::Column) -> Expr {
    Expr::col((Issues, column))
}

pub(super) fn julianday(time: Expr) -> Expr {
    Func::cust("julianday").arg(time).into()
}

pub(super) fn date(time: Expr) -> Expr {
    Func::cust("date").arg(time).into()
}

pub(super) fn unixepoch(time: Expr) -> Expr {
    Func::cust("unixepoch").arg(time).into()
}

/// `value`, or `fallback` when it is null.
pub(super) fn or_else(value: Expr, fallback: impl Into<Expr>) -> Expr {
    Func::coalesce([value, fallback.into()]).into()
}

/// A failed or timed-out run.
pub(super) fn failed() -> Expr {
    run(runs::Column::Status).is_in(["failed", "timed_out"])
}

/// How many rows meet `condition`; null when there are none.
pub(super) fn sum_of(condition: Expr) -> Expr {
    Expr::expr(Expr::case(condition, 1).finally(0)).sum()
}

/// How many rows meet `condition`, never null.
pub(super) fn count_of(condition: Expr) -> Expr {
    Expr::expr(Expr::case(condition, 1)).count()
}

/// The minutes the runs that meet `condition` spent between start and
/// finish, never below zero for one run. The zeroes are REAL so the column
/// stays one.
pub(super) fn active_minutes(condition: Expr) -> Expr {
    let finished = julianday(run(runs::Column::FinishedAt));
    let started = julianday(run(runs::Column::StartedAt));
    let minutes = Func::cust("max")
        .arg(Expr::val(0.0_f64))
        .arg(finished.sub(started).mul(1440));
    or_else(Expr::expr(Expr::case(condition, minutes)).sum(), 0.0_f64)
}

/// The model a run is counted under: the name the run reported. A run that died
/// before its model answered reported none, and its agent may name the model by
/// a short alias (`sonnet`), so it takes the name other runs with the same
/// setting reported most often. Only when none ever did does the setting stand.
pub(super) fn model() -> Expr {
    let named = Alias::new("named");
    let reported = Query::select()
        .column((named.clone(), runs::Column::ActualModel))
        .from_as(Runs, named.clone())
        .and_where(
            Expr::col((named.clone(), runs::Column::Model)).equals((Runs, runs::Column::Model)),
        )
        .and_where(Expr::col((named.clone(), runs::Column::ActualModel)).is_not_null())
        .group_by_col((named.clone(), runs::Column::ActualModel))
        .order_by_expr(Expr::col(Asterisk).count(), Order::Desc)
        .order_by((named, runs::Column::ActualModel), Order::Asc)
        .limit(1)
        .to_owned();
    Func::coalesce([
        run(runs::Column::ActualModel),
        Expr::from(reported),
        run(runs::Column::Model),
    ])
    .into()
}

/// A result column by the name the select gave it. `group by` and `order by`
/// name the alias, as the SQL did, so SQLite resolves `model` the same way.
pub(super) fn named(alias: &str) -> Expr {
    Expr::col(Alias::new(alias))
}

/// Every run of a task, the tasks joined so they can be filtered.
pub(super) fn runs_of_tasks() -> Select<Runs> {
    Runs::find()
        .select_only()
        .join(JoinType::InnerJoin, runs::Relation::Issues.def())
}

/// The sums every run report gives.
pub(super) fn with_totals(select: Select<Runs>) -> Select<Runs> {
    let both_times = run(runs::Column::StartedAt)
        .is_not_null()
        .and(run(runs::Column::FinishedAt).is_not_null());
    select
        .expr_as(Expr::col(Asterisk).count(), "runs")
        .expr_as(
            sum_of(run(runs::Column::Status).eq("succeeded")),
            "succeeded",
        )
        .expr_as(sum_of(failed()), "failed")
        .expr_as(
            sum_of(run(runs::Column::Status).eq("cancelled")),
            "cancelled",
        )
        .expr_as(or_else(run(runs::Column::TokensIn).sum(), 0), "tokens_in")
        .expr_as(or_else(run(runs::Column::TokensOut).sum(), 0), "tokens_out")
        .expr_as(
            or_else(run(runs::Column::CacheReadTokens).sum(), 0),
            "cache_read",
        )
        .expr_as(
            or_else(run(runs::Column::CacheWriteTokens).sum(), 0),
            "cache_write",
        )
        .expr_as(
            run(runs::Column::ApiEquivalentUsd).count(),
            "known_cost_runs",
        )
        .expr_as(
            or_else(run(runs::Column::ApiEquivalentUsd).sum(), 0.0_f64),
            "equivalent_usd",
        )
        .expr_as(run(runs::Column::ActualCostUsd).count(), "known_cash_runs")
        .expr_as(
            or_else(run(runs::Column::ActualCostUsd).sum(), 0.0_f64),
            "cash_usd",
        )
        .expr_as(count_of(both_times.clone()), "active_runs")
        .expr_as(active_minutes(both_times), "active_minutes")
        .expr_as(run(runs::Column::ModelTurns).count(), "known_turn_runs")
        .expr_as(or_else(run(runs::Column::ModelTurns).sum(), 0), "turns")
        .expr_as(run(runs::Column::ToolCalls).count(), "known_tool_runs")
        .expr_as(or_else(run(runs::Column::ToolCalls).sum(), 0), "tools")
}

/// Narrows `condition` to the agent and the model the scope names, when it
/// names them.
pub(super) fn chosen(condition: Condition, scope: Scope<'_>) -> Condition {
    condition
        .add_option(
            scope
                .agent_id
                .map(|agent| run(runs::Column::AgentId).eq(agent)),
        )
        .add_option(scope.model.map(|name| model().eq(name)))
}

/// The scope's runs, dated by when they finished.
pub(super) fn finished_in(scope: Scope<'_>) -> Condition {
    let finished = unixepoch(run(runs::Column::FinishedAt));
    let window = Condition::all()
        .add(task(issues::Column::WorkspaceId).eq(scope.workspace_id))
        .add(finished.clone().gte(scope.start))
        .add(finished.lt(scope.end));
    chosen(window, scope)
}

/// The runs behind tasks merged in the window. Only the runs that match the
/// agent and model count, so choosing an agent shows that agent's share of each
/// task; a task none of them touched is left out. Runs after the merge are not
/// part of the task.
pub(super) fn merged_in(scope: Scope<'_>) -> Condition {
    let merged = unixepoch(task(issues::Column::MergedAt));
    let window = Condition::all()
        .add(task(issues::Column::WorkspaceId).eq(scope.workspace_id))
        .add(task(issues::Column::MergedAt).is_not_null())
        .add(merged.clone().gte(scope.start))
        .add(merged.lt(scope.end))
        .add(run(runs::Column::FinishedAt).is_not_null())
        .add(
            julianday(run(runs::Column::FinishedAt)).lte(julianday(task(issues::Column::MergedAt))),
        );
    chosen(window, scope)
}

/// What the runs of merged tasks took, read as a `Cohort`.
pub(super) fn with_cohort(select: Select<Runs>) -> Select<Runs> {
    let started = run(runs::Column::StartedAt).is_not_null();
    select
        .expr_as(task(issues::Column::Id).count_distinct(), "tasks")
        .expr_as(run(runs::Column::Id).count(), "runs")
        .expr_as(or_else(sum_of(failed()), 0), "failed_runs")
        .expr_as(
            or_else(sum_of(run(runs::Column::Status).eq("succeeded")), 0),
            "succeeded_runs",
        )
        .expr_as(or_else(run(runs::Column::TokensIn).sum(), 0), "tokens_in")
        .expr_as(or_else(run(runs::Column::TokensOut).sum(), 0), "tokens_out")
        .expr_as(count_of(started.clone()), "active_runs")
        .expr_as(active_minutes(started), "active_minutes")
        .expr_as(
            run(runs::Column::ApiEquivalentUsd).count(),
            "known_cost_runs",
        )
        .expr_as(
            or_else(run(runs::Column::ApiEquivalentUsd).sum(), 0.0_f64),
            "equivalent_usd",
        )
        .expr_as(run(runs::Column::ModelTurns).count(), "known_turn_runs")
        .expr_as(or_else(run(runs::Column::ModelTurns).sum(), 0), "turns")
        .expr_as(run(runs::Column::ToolCalls).count(), "known_tool_runs")
        .expr_as(or_else(run(runs::Column::ToolCalls).sum(), 0), "tools")
}

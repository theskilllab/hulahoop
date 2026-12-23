//! Workspace-scoped cost reporting. Run activity is dated by finish; task effort
//! is attributed to the period its issue merged, including earlier failed runs.
use async_graphql::Json;
use chrono::{DateTime, Datelike, Duration, TimeZone, Utc};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::db::Db;
use crate::services::costs::{By, Scope};
use crate::services::CostService;

fn window(period: &str) -> async_graphql::Result<(DateTime<Utc>, DateTime<Utc>)> {
    let end = Utc::now();
    let midnight = Utc
        .with_ymd_and_hms(end.year(), end.month(), end.day(), 0, 0, 0)
        .single()
        .expect("valid UTC day");
    let start = match period {
        "today" => midnight,
        "3d" => midnight - Duration::days(2),
        "7d" => midnight - Duration::days(6),
        "30d" => midnight - Duration::days(29),
        "mtd" => Utc
            .with_ymd_and_hms(end.year(), end.month(), 1, 0, 0, 0)
            .single()
            .expect("valid UTC month"),
        _ => return Err("period must be today, 3d, 7d, 30d or mtd".into()),
    };
    Ok((start, end))
}

fn prior_window(
    period: &str,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
) -> (DateTime<Utc>, DateTime<Utc>) {
    match period {
        // Yesterday up to the same time of day, so a morning compares with a morning.
        "today" => (start - Duration::days(1), end - Duration::days(1)),
        "3d" => (start - Duration::days(3), end - Duration::days(3)),
        "7d" => (start - Duration::days(7), end - Duration::days(7)),
        "30d" => (start - Duration::days(30), end - Duration::days(30)),
        _ => {
            let last_month = start - Duration::days(1);
            let first = Utc
                .with_ymd_and_hms(last_month.year(), last_month.month(), 1, 0, 0, 0)
                .single()
                .expect("valid UTC month");
            (first, first + (end - start).min(start - first))
        }
    }
}

pub async fn report(
    db: &Db,
    workspace: Uuid,
    period: &str,
    agent: Option<Uuid>,
    model: Option<&str>,
) -> async_graphql::Result<Json<Value>> {
    let costs = CostService::new(db);
    let (start, end) = window(period)?;
    let (prior, prior_end) = prior_window(period, start, end);
    let scope = Scope {
        workspace_id: workspace,
        start: start.timestamp(),
        end: end.timestamp(),
        agent_id: agent,
        model,
    };
    let before = Scope {
        start: prior.timestamp(),
        end: prior_end.timestamp(),
        ..scope
    };
    let current = costs.totals(scope).await?;
    let previous = costs.totals(before).await?;
    let tasks = costs.cohort(scope).await?;
    let prior_tasks = costs.cohort(before).await?;
    let model_tasks = costs.model_cohorts(scope).await?;
    let pairs = costs.pairs(workspace).await?;
    let daily = costs.breakdown(scope, By::Day).await?;
    let daily_models = costs.daily_models(scope).await?;
    let projects = costs.projects(scope).await?;
    let daily_projects = costs.daily_projects(scope).await?;
    let agents = costs.breakdown(scope, By::Agent).await?;
    let models = costs.breakdown(scope, By::Model).await?;
    let reasons = costs.breakdown(scope, By::FailureReason).await?;
    // The month so far, for every agent and model: budgets and plans are not
    // filtered.
    let (month_start, _) = window("mtd")?;
    let this_month = Scope {
        start: month_start.timestamp(),
        agent_id: None,
        model: None,
        ..scope
    };
    let month = costs.totals(this_month).await?;
    let plan_usage = costs.breakdown(this_month, By::Connector).await?;
    let next_month = if end.month() == 12 {
        Utc.with_ymd_and_hms(end.year() + 1, 1, 1, 0, 0, 0)
    } else {
        Utc.with_ymd_and_hms(end.year(), end.month() + 1, 1, 0, 0, 0)
    }
    .single()
    .expect("valid UTC month");
    let unsuccessful_tasks = costs.unsuccessful_tasks(scope).await?;
    let failures = costs.failures(scope, 15).await?;
    let settings = costs.settings(workspace).await?;
    let plans = costs.plans(workspace).await?;
    Ok(Json(json!({
        "period": period, "start": start, "end": end, "priorStart": prior,
        "current": current, "previous": previous, "tasks": tasks, "priorTasks": prior_tasks,
        "modelTasks": model_tasks, "pairs": pairs,
        "month": month, "planUsage": plan_usage, "monthElapsedDays": (end - month_start).num_seconds() as f64 / 86_400.0,
        "monthTotalDays": (next_month - month_start).num_days(), "unsuccessfulTasks": unsuccessful_tasks,
        "daily": daily, "dailyModels": daily_models,
        "projects": projects, "dailyProjects": daily_projects, "agents": agents, "models": models,
        "failureReasons": reasons,
        "failures": failures,
        "settings": {"apiBudgetUsd": settings.as_ref().and_then(|s| s.0),
                     "successTargetPercent": settings.as_ref().and_then(|s| s.1)},
        "plans": plans.into_iter().map(|plan| json!({
            "connectorId": plan.connector_id, "label": plan.label,
            "monthlyFeeUsd": plan.monthly_fee_usd, "allowanceTokens": plan.allowance_tokens
        })).collect::<Vec<_>>()
    })))
}

pub async fn save_settings(
    db: &Db,
    workspace: Uuid,
    budget: Option<f64>,
    target: Option<f64>,
) -> async_graphql::Result<bool> {
    if budget.is_some_and(|v| !v.is_finite() || v < 0.0)
        || target.is_some_and(|v| !v.is_finite() || !(0.0..=100.0).contains(&v))
    {
        return Err("budget must be nonnegative and success target between 0 and 100".into());
    }
    CostService::new(db)
        .save_settings(workspace, budget, target)
        .await?;
    Ok(true)
}

pub async fn save_plan(
    db: &Db,
    workspace: Uuid,
    connector: &str,
    label: &str,
    fee: f64,
    allowance: Option<i64>,
) -> async_graphql::Result<bool> {
    if !matches!(
        connector,
        "claude-sub" | "codex-sub" | "opencode-go" | "claude-api"
    ) || label.trim().is_empty()
        || label.len() > 80
        || !fee.is_finite()
        || fee < 0.0
        || allowance.is_some_and(|value| value < 0)
    {
        return Err("invalid plan, fee, or allowance".into());
    }
    CostService::new(db)
        .save_plan(workspace, connector, label.trim(), fee, allowance)
        .await?;
    Ok(true)
}

#[cfg(test)]
mod tests;

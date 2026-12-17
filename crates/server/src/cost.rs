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
mod tests {
    use super::*;
    use crate::auth::CurrentUser;
    use crate::engine::Engine;
    use crate::gql::testing::schema_as_owner;
    use std::sync::Arc;
    use std::{env, fs};

    #[test]
    fn prior_period_matches_calendar_days_and_partial_day() {
        let end = Utc
            .with_ymd_and_hms(2026, 3, 31, 12, 0, 0)
            .single()
            .unwrap();
        let start = Utc.with_ymd_and_hms(2026, 3, 1, 0, 0, 0).single().unwrap();
        let (prior, prior_end) = prior_window("mtd", start, end);
        assert_eq!(prior.date_naive().to_string(), "2026-02-01");
        assert_eq!(prior_end.date_naive().to_string(), "2026-03-01");
        let (prior, prior_end) = prior_window("7d", end - Duration::days(6), end);
        assert_eq!(prior_end - prior, end - (end - Duration::days(6)));
        let midnight = Utc.with_ymd_and_hms(2026, 3, 31, 0, 0, 0).single().unwrap();
        let (prior, prior_end) = prior_window("today", midnight, end);
        assert_eq!(prior.to_rfc3339(), "2026-03-30T00:00:00+00:00");
        assert_eq!(prior_end.to_rfc3339(), "2026-03-30T12:00:00+00:00");
        let (start, now) = window("today").unwrap();
        assert_eq!(start.date_naive(), now.date_naive());
        assert_eq!(start.time(), chrono::NaiveTime::MIN);
    }

    #[tokio::test]
    #[expect(
        clippy::too_many_lines,
        reason = "longer than the limit when it was set; split it"
    )]
    async fn task_cohort_includes_failed_attempts_and_period_report_is_uncapped() {
        let directory = env::temp_dir().join(format!("hulahoop-cost-{}", Uuid::now_v7()));
        let db = Db::open(&directory).await.unwrap();
        let workspace = db.seed_local().await.unwrap();
        let (project, repo, agent, issue) = (
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
        );
        let now = Utc::now() - Duration::seconds(3);
        sqlx::query(
            "insert into projects (id, workspace_id, name, created_at) values (?,?, 'Cost test',?)",
        )
        .bind(project)
        .bind(workspace)
        .bind(now)
        .execute(&db.pool)
        .await
        .unwrap();
        sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?, 'repo','/tmp/repo','1',?)")
            .bind(repo).bind(project).bind(now).execute(&db.pool).await.unwrap();
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?, 'builder','pi','model-x',?,?)")
            .bind(agent).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
        sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at, merged_at) values (?,?,?,?, 'CST-1',1,'Task','done',?,?,?)")
            .bind(issue).bind(workspace).bind(project).bind(repo)
            .bind(now - Duration::days(2)).bind(now).bind(now).execute(&db.pool).await.unwrap();
        for (index, status) in ["failed", "succeeded"].iter().enumerate() {
            sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, base_bookmark, prompt_revision, artifact_dir, status, model, tokens_in, tokens_out, api_equivalent_usd, actual_cost_usd, started_at, finished_at, created_at)
                values (?,?,?,?, 'main','prompt','/tmp',?,?,?,?,?, ?,?,?,?)")
                .bind(Uuid::now_v7()).bind(issue).bind(repo).bind(agent)
                .bind(status).bind(if index == 0 { "model-y" } else { "model-x" })
                .bind(100i64).bind(20i64).bind(0.25f64).bind(0.25f64)
                .bind(now - Duration::minutes(10)).bind(now).bind(now).execute(&db.pool).await.unwrap();
        }
        let full = report(&db, workspace, "7d", None, None).await.unwrap().0;
        assert_eq!(full["current"]["runs"], 2);
        assert_eq!(full["tasks"]["tasks"], 1);
        assert_eq!(full["tasks"]["failedRuns"], 1);
        assert_eq!(full["tasks"]["runs"], 2);
        assert_eq!(full["tasks"]["equivalentUsd"], 0.5);
        assert_eq!(full["dailyModels"].as_array().unwrap().len(), 2);
        assert_eq!(full["failureReasons"][0]["equivalentUsd"], 0.25);
        assert_eq!(full["month"]["runs"], 2);
        // A post-merge rerun is period activity, but cannot rewrite completed-task effort.
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, base_bookmark, prompt_revision, artifact_dir, status, model, tokens_in, tokens_out, api_equivalent_usd, finished_at, created_at)
            values (?,?,?,?, 'main','prompt','/tmp','failed','late-model',100,20,9.0,?,?)")
            .bind(Uuid::now_v7()).bind(issue).bind(repo).bind(agent)
            .bind(now + Duration::seconds(1)).bind(now + Duration::seconds(1))
            .execute(&db.pool).await.unwrap();
        let revised = report(&db, workspace, "7d", None, None).await.unwrap().0;
        assert_eq!(revised["current"]["runs"], 3);
        assert_eq!(revised["tasks"]["runs"], 2);
        assert_eq!(revised["tasks"]["equivalentUsd"], 0.5);
        assert_eq!(
            report(&db, workspace, "7d", None, Some("late-model"))
                .await
                .unwrap()
                .0["tasks"]["tasks"],
            0
        );
        let empty_issue = Uuid::now_v7();
        sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at, merged_at)
            values (?,?,?,?, 'CST-2',2,'No runs','done',?,?,?)")
            .bind(empty_issue).bind(workspace).bind(project).bind(repo)
            .bind(now - Duration::days(1)).bind(now).bind(now).execute(&db.pool).await.unwrap();
        // A task merged without a run has no agent effort to average in.
        assert_eq!(
            report(&db, workspace, "7d", None, None).await.unwrap().0["tasks"]["tasks"],
            1
        );
        assert_eq!(
            report(&db, workspace, "3d", None, None).await.unwrap().0["tasks"]["tasks"],
            1
        );
        let filtered = report(&db, workspace, "7d", Some(agent), Some("model-x"))
            .await
            .unwrap()
            .0;
        assert_eq!(filtered["current"]["runs"], 1);
        assert_eq!(filtered["tasks"]["tasks"], 1);
        assert_eq!(filtered["tasks"]["runs"], 1); // only the chosen model's share of the task
        assert_eq!(filtered["tasks"]["equivalentUsd"], 0.25);
        let by_model = full["modelTasks"].as_array().unwrap();
        assert_eq!(by_model.len(), 2);
        assert_eq!(by_model[0]["label"], "model-x");
        assert_eq!(by_model[0]["tasks"], 1);
        assert_eq!(by_model[0]["tokensIn"], 100);
        let pairs = revised["pairs"].as_array().unwrap();
        assert_eq!(pairs.len(), 3); // every model the agent has run with, merged or not
        assert!(pairs
            .iter()
            .all(|pair| pair["agentId"] == agent.to_string()));
        save_settings(&db, workspace, Some(150.0), Some(80.0))
            .await
            .unwrap();
        assert_eq!(
            report(&db, workspace, "mtd", None, None).await.unwrap().0["settings"]["apiBudgetUsd"],
            150.0
        );
        sqlx::query(
            "update runs set actual_model = 'model-z' where issue_id = ? and status = 'succeeded'",
        )
        .bind(issue)
        .execute(&db.pool)
        .await
        .unwrap();
        let observed = report(&db, workspace, "7d", None, Some("model-z"))
            .await
            .unwrap()
            .0;
        assert_eq!(observed["current"]["runs"], 1);
        assert_eq!(observed["tasks"]["runs"], 1);
        assert_eq!(observed["models"][0]["label"], "model-z");
        // A run that died before its model answered reported no name. It is
        // counted with the runs that share its setting, not under the setting.
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, base_bookmark, prompt_revision, artifact_dir, status, model, finished_at, created_at)
            values (?,?,?,?, 'main','prompt','/tmp','failed','model-x',?,?)")
            .bind(Uuid::now_v7()).bind(issue).bind(repo).bind(agent)
            .bind(now + Duration::seconds(1)).bind(now + Duration::seconds(1))
            .execute(&db.pool).await.unwrap();
        let folded = report(&db, workspace, "7d", None, Some("model-z"))
            .await
            .unwrap()
            .0;
        assert_eq!(folded["current"]["runs"], 2);
        let whole = report(&db, workspace, "7d", None, None).await.unwrap().0;
        for list in ["models", "pairs", "dailyModels"] {
            let key = if list == "models" { "label" } else { "model" };
            assert!(
                whole[list]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|row| row[key] != "model-x"),
                "{list} still names the setting"
            );
        }
        // A setting no run ever reported a name for keeps its own name.
        assert!(whole["models"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["label"] == "late-model"));
        let gql_db = Db {
            pool: db.pool.clone(),
            orm: db.orm.clone(),
            data_dir: db.data_dir.clone(),
            changes: db.changes.clone(),
        };
        let schema = schema_as_owner(Arc::new(Engine::new(gql_db))).await;
        let result = schema
            .execute(format!(
                "query {{ costReport(workspaceId: \"{workspace}\", period: \"7d\") }}"
            ))
            .await;
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert_eq!(
            result.data.into_json().unwrap()["costReport"]["tasks"]["tasks"],
            1
        );
        let owner = db.local_user_id().await.unwrap();
        let save = async_graphql::Request::new(format!("mutation {{ saveCostPlan(workspaceId: \"{workspace}\", connectorId: \"claude-sub\", label: \"Claude Max\", monthlyFeeUsd: 100.0, allowanceTokens: 16000000) }}"))
            .data(CurrentUser { id: owner });
        let mutation = schema.execute(save).await;
        assert!(mutation.errors.is_empty(), "{:?}", mutation.errors);
        assert_eq!(mutation.data.into_json().unwrap()["saveCostPlan"], true);
        assert_eq!(
            report(&db, workspace, "mtd", None, None).await.unwrap().0["plans"][0]
                ["allowanceTokens"],
            16_000_000
        );
        sqlx::query("update runs set connector_id = 'claude-sub' where issue_id = ? and status = 'succeeded'")
            .bind(issue).execute(&db.pool).await.unwrap();
        let with_plan_usage = report(&db, workspace, "mtd", None, None).await.unwrap().0;
        let subscription = with_plan_usage["planUsage"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["label"] == "claude-sub")
            .unwrap();
        assert_eq!(subscription["runs"], 1);
        assert_eq!(subscription["tokensIn"], 100);
        sqlx::query("update runs set status = 'timed_out', failure_category = 'timeout' where issue_id = ? and status = 'failed' and api_equivalent_usd = 0.25")
            .bind(issue).execute(&db.pool).await.unwrap();
        let with_timeout = report(&db, workspace, "7d", None, None).await.unwrap().0;
        assert_eq!(with_timeout["tasks"]["failedRuns"], 1);
        assert_eq!(with_timeout["current"]["failed"], 3); // timeout + the two post-merge failures
        assert_eq!(
            with_timeout["failureReasons"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["label"] == "timeout")
                .unwrap()["equivalentUsd"],
            0.25
        );
        let queued = Uuid::now_v7();
        let artifact_dir = directory.join("queued");
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, base_bookmark, prompt_revision, artifact_dir, status, model, created_at)
            values (?, ?, ?, ?, 'main', 'prompt', ?, 'queued', 'model-x', ?)")
            .bind(queued).bind(issue).bind(repo).bind(agent).bind(artifact_dir.to_str().unwrap())
            .bind(now).execute(&db.pool).await.unwrap();
        let engine = Engine::new(Db {
            pool: db.pool.clone(),
            orm: db.orm.clone(),
            data_dir: directory.clone(),
            changes: db.changes.clone(),
        });
        let cancelled = engine.cancel_run(queued).await.unwrap();
        assert_eq!(cancelled.api_equivalent_usd, Some(0.0));
        assert_eq!(cancelled.actual_cost_usd, Some(0.0));
        assert_eq!(cancelled.cost_source.as_deref(), Some("never_started"));
        db.pool.close().await;
        let _ = fs::remove_dir_all(directory);
    }
}

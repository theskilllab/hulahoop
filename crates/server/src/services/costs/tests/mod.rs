mod same_as_sql;

use super::*;
use crate::services::testing::TestDb;
use chrono::{DateTime, Duration};

#[tokio::test]
async fn a_budget_and_a_plan_are_replaced_not_added_to() {
    let (db, workspace) = TestDb::new("costs").await;
    let costs = CostService::new(&db);
    assert_eq!(costs.settings(workspace).await.unwrap(), None);
    assert!(costs.plans(workspace).await.unwrap().is_empty());

    costs
        .save_settings(workspace, Some(50.0), None)
        .await
        .unwrap();
    costs
        .save_settings(workspace, None, Some(80.0))
        .await
        .unwrap();
    assert_eq!(
        costs.settings(workspace).await.unwrap(),
        Some((None, Some(80.0)))
    );

    costs
        .save_plan(workspace, "claude-sub", "Max", 100.0, None)
        .await
        .unwrap();
    costs
        .save_plan(workspace, "claude-sub", "Max 20x", 200.0, Some(1_000))
        .await
        .unwrap();
    costs
        .save_plan(workspace, "codex-sub", "Codex", 20.0, None)
        .await
        .unwrap();
    let plans = costs.plans(workspace).await.unwrap();
    let labels: Vec<&str> = plans.iter().map(|plan| plan.label.as_str()).collect();
    assert_eq!(labels, ["Codex", "Max 20x"]);
    assert_eq!(
        (plans[1].monthly_fee_usd, plans[1].allowance_tokens),
        (200.0, Some(1_000))
    );
}

#[tokio::test]
async fn an_empty_workspace_reports_zeroes_not_errors() {
    let (db, workspace) = TestDb::new("costs").await;
    let costs = CostService::new(&db);
    let scope = Scope {
        workspace_id: workspace,
        start: 0,
        end: i64::MAX / 2,
        agent_id: None,
        model: None,
    };

    let totals = costs.totals(scope).await.unwrap();
    assert_eq!(
        (totals.runs, totals.tokens_in, totals.equivalent_usd),
        (0, 0, 0.0)
    );
    assert_eq!(costs.cohort(scope).await.unwrap().tasks, 0);
    for by in [
        By::Day,
        By::Agent,
        By::Model,
        By::FailureReason,
        By::Connector,
    ] {
        assert!(costs.breakdown(scope, by).await.unwrap().is_empty());
    }
    assert!(costs.daily_models(scope).await.unwrap().is_empty());
    assert!(costs.model_cohorts(scope).await.unwrap().is_empty());
    assert!(costs.pairs(workspace).await.unwrap().is_empty());
    assert!(costs.failures(scope, 15).await.unwrap().is_empty());
    assert_eq!(costs.unsuccessful_tasks(scope).await.unwrap(), 0);
}

/// A task in `workspace`, in `project` when one is named.
async fn seed_task(db: &Db, workspace: Uuid, project: Option<Uuid>, key: &str) -> Uuid {
    let id = Uuid::now_v7();
    let number: i64 = key.rsplit('-').next().unwrap().parse().unwrap();
    sqlx::query("insert into issues (id, workspace_id, project_id, issue_key, number, title, status, created_at, updated_at) values (?,?,?,?,?,'Task','in_progress',?,?)")
        .bind(id).bind(workspace).bind(project).bind(key).bind(number)
        .bind(Utc::now()).bind(Utc::now())
        .execute(&db.pool).await.unwrap();
    id
}

/// A finished run on `task`, priced at `usd` when it has a price.
async fn seed_run(db: &Db, task: Uuid, agent: Uuid, usd: Option<f64>, finished: DateTime<Utc>) {
    sqlx::query("insert into runs (id, issue_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, tokens_in, api_equivalent_usd, finished_at, created_at) values (?,?,?,1,'main','prompt','/tmp','succeeded','model-x',10,?,?,?)")
        .bind(Uuid::now_v7()).bind(task).bind(agent).bind(usd)
        .bind(finished).bind(finished)
        .execute(&db.pool).await.unwrap();
}

#[tokio::test]
async fn runs_are_summed_per_project_and_per_project_and_day() {
    let (db, workspace) = TestDb::new("costs").await;
    let project = Uuid::now_v7();
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?,'Alpha',?)")
        .bind(project)
        .bind(workspace)
        .bind(Utc::now())
        .execute(&db.pool)
        .await
        .unwrap();
    let agent = Uuid::now_v7();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,'Builder','pi','model-x',?,?)")
        .bind(agent).bind(workspace).bind(Utc::now()).bind(Utc::now())
        .execute(&db.pool).await.unwrap();
    let inside = seed_task(&db, workspace, Some(project), "TSK-1").await;
    let loose = seed_task(&db, workspace, None, "TSK-2").await;
    let (today, yesterday) = (Utc::now(), Utc::now() - Duration::days(1));
    seed_run(&db, inside, agent, Some(1.0), today).await;
    seed_run(&db, inside, agent, None, yesterday).await;
    seed_run(&db, loose, agent, Some(0.5), today).await;
    let scope = Scope {
        workspace_id: workspace,
        start: (yesterday - Duration::hours(1)).timestamp(),
        end: (today + Duration::hours(1)).timestamp(),
        agent_id: None,
        model: None,
    };
    let costs = CostService::new(&db);

    let projects = costs.projects(scope).await.unwrap();
    let rows: Vec<(Option<Uuid>, &str, i64, i64, f64)> = projects
        .iter()
        .map(|p| {
            let t = &p.totals;
            (
                p.project_id,
                p.project.as_str(),
                t.runs,
                t.known_cost_runs,
                t.equivalent_usd,
            )
        })
        .collect();
    assert_eq!(
        rows,
        [(None, "", 1, 1, 0.5), (Some(project), "Alpha", 2, 1, 1.0)]
    );

    let daily = costs.daily_projects(scope).await.unwrap();
    let days: Vec<(&str, Option<Uuid>, i64)> = daily
        .iter()
        .map(|d| (d.day.as_str(), d.project_id, d.totals.runs))
        .collect();
    let (first, last) = (
        yesterday.date_naive().to_string(),
        today.date_naive().to_string(),
    );
    assert_eq!(
        days,
        [
            (first.as_str(), Some(project), 1),
            (last.as_str(), None, 1),
            (last.as_str(), Some(project), 1)
        ]
    );
}

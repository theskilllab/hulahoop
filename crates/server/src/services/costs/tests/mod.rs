use super::*;
use crate::services::testing::TestDb;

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

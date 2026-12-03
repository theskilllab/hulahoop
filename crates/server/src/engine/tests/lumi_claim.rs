use super::*;
use crate::db;
use crate::services::RunnerJobService;
use std::{env, fs};

#[tokio::test]
async fn lumi_lane_claims_questions_while_normal_job_is_queued() {
    let directory = env::temp_dir().join(format!("hulahoop-claims-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let project = Uuid::now_v7();
    let repo = Uuid::now_v7();
    sqlx::query(
        "insert into projects (id, workspace_id, name, created_at) values (?,?, 'Claims',?)",
    )
    .bind(project)
    .bind(workspace)
    .bind(db::now_rfc3339())
    .execute(&db.pool)
    .await
    .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?, 'repo','/tmp/repo','1',?)")
            .bind(repo).bind(project).bind(db::now_rfc3339())
            .execute(&db.pool).await.unwrap();
    let engine = Engine::new(db);
    let normal = RunnerJobService::new(&engine.db)
        .queue(repo, None, "fetch", serde_json::json!({}))
        .await
        .unwrap();
    let lumi = RunnerJobService::new(&engine.db)
        .queue(
            repo,
            None,
            "lumi",
            serde_json::json!({"workspace_id": workspace.to_string()}),
        )
        .await
        .unwrap();
    assert_eq!(
        RunnerJobService::new(&engine.db)
            .claim(true)
            .await
            .unwrap()
            .unwrap()
            .id,
        lumi
    );
    assert_eq!(
        RunnerJobService::new(&engine.db)
            .claim(false)
            .await
            .unwrap()
            .unwrap()
            .id,
        normal
    );
    assert!(RunnerJobService::new(&engine.db)
        .claim(true)
        .await
        .unwrap()
        .is_none());
    sqlx::query("update runner_jobs set claimed_at = ? where id = ?")
        .bind((Utc::now() - chrono::Duration::minutes(13)).to_rfc3339())
        .bind(lumi)
        .execute(&engine.db.pool)
        .await
        .unwrap();
    engine.reap_lumi_jobs().await.unwrap();
    engine
        .complete_job(lumi, serde_json::json!({"reply": "late reply"}), None)
        .await
        .unwrap();
    let (count,): (i64,) = sqlx::query_as("select count(*) from lumi_messages where job_id = ?")
        .bind(lumi)
        .fetch_one(&engine.db.pool)
        .await
        .unwrap();
    assert_eq!(count, 1);
    let (status,): (String,) = sqlx::query_as("select status from runner_jobs where id = ?")
        .bind(lumi)
        .fetch_one(&engine.db.pool)
        .await
        .unwrap();
    assert_eq!(status, "failed");
    let _ = fs::remove_dir_all(directory);
}

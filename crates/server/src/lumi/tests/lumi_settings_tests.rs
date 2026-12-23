use crate::db::Db;
use crate::engine::Engine;
use std::{env, fs};

#[tokio::test]
async fn claude_code_refuses_a_pi_model_id() {
    let directory = env::temp_dir().join(format!("hulahoop-lumi-set-{}", uuid::Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let engine = Engine::new(db);

    let refused = engine
        .set_workspace_lumi(workspace, "claude_code", "anthropic/claude-fable-5-2")
        .await;
    assert!(refused.is_err());
    assert!(refused.unwrap_err().to_string().contains("Claude Code"));

    let saved = engine
        .set_workspace_lumi(workspace, "claude_code", "sonnet")
        .await
        .unwrap();
    assert_eq!(saved.lumi_model.as_deref(), Some("sonnet"));

    let pi = engine
        .set_workspace_lumi(workspace, "pi", "anthropic/claude-fable-5-2")
        .await
        .unwrap();
    assert_eq!(pi.lumi_model.as_deref(), Some("anthropic/claude-fable-5-2"));

    let _ = fs::remove_dir_all(directory);
}

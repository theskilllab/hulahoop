//! Migration 0044 removes the saved Pi login: nothing reads it any more, and
//! an agent that chose it becomes Automatic.

use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions};
use std::str::FromStr;
use uuid::Uuid;

/// The first migration that knows nothing of the Pi login.
const REMOVED_IN: i64 = 44;

/// A database migrated up to, not including, [`REMOVED_IN`].
async fn before_removal(directory: &std::path::Path) -> SqlitePool {
    std::fs::create_dir_all(directory).unwrap();
    let options = SqliteConnectOptions::from_str(&format!(
        "sqlite://{}",
        directory.join("db.sqlite").display()
    ))
    .unwrap()
    .create_if_missing(true)
    .foreign_keys(false);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .unwrap();
    let mut before = sqlx::migrate!("./migrations");
    before.migrations = before
        .migrations
        .iter()
        .filter(|migration| migration.version < REMOVED_IN)
        .cloned()
        .collect::<Vec<_>>()
        .into();
    before.run(&pool).await.unwrap();
    pool
}

async fn store(pool: &SqlitePool, provider: &str, kind: &str) {
    sqlx::query("insert into connectors (id, provider, kind, secret_ciphertext, created_at, updated_at) values (?,?,?,'sealed','2026-01-01','2026-01-01')")
        .bind(Uuid::now_v7()).bind(provider).bind(kind)
        .execute(pool).await.unwrap();
}

async fn agent(pool: &SqlitePool, connector: Option<&str>) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, connector, created_at, updated_at) values (?,?,?,'pi','opencode-go/glm-5',?,'2026-01-01','2026-01-01')")
        .bind(id).bind(Uuid::now_v7()).bind(format!("agent-{id}")).bind(connector)
        .execute(pool).await.unwrap();
    id
}

async fn plan(pool: &SqlitePool, connector: &str) {
    sqlx::query("insert into cost_plans (workspace_id, connector_id, label, monthly_fee_usd, allowance_tokens) values (?,?,?,10.0,null)")
        .bind(Uuid::now_v7()).bind(connector).bind(format!("{connector} plan"))
        .execute(pool).await.unwrap();
}

async fn connector_of(pool: &SqlitePool, agent: Uuid) -> Option<String> {
    sqlx::query_scalar("select connector from agents where id = ?")
        .bind(agent)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn the_saved_pi_login_and_everything_naming_it_is_removed() {
    let directory = std::env::temp_dir().join(format!("hulahoop-0044-{}", Uuid::now_v7()));
    let pool = before_removal(&directory).await;
    store(&pool, "pi", "subscription").await;
    store(&pool, "claude_code", "subscription").await;
    store(&pool, "opencode_go", "api_key").await;
    let on_pi = agent(&pool, Some("pi")).await;
    let on_go = agent(&pool, Some("opencode-go")).await;
    let automatic = agent(&pool, None).await;
    plan(&pool, "pi").await;
    plan(&pool, "opencode-go").await;

    sqlx::migrate!("./migrations").run(&pool).await.unwrap();

    let providers: Vec<(String, String)> =
        sqlx::query_as("select provider, kind from connectors order by provider")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        providers,
        vec![
            ("claude_code".to_string(), "subscription".to_string()),
            ("opencode_go".to_string(), "api_key".to_string()),
        ]
    );
    assert_eq!(connector_of(&pool, on_pi).await, None, "becomes Automatic");
    assert_eq!(
        connector_of(&pool, on_go).await.as_deref(),
        Some("opencode-go")
    );
    assert_eq!(connector_of(&pool, automatic).await, None);
    let plans: Vec<String> = sqlx::query_scalar("select connector_id from cost_plans")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(plans, vec!["opencode-go".to_string()]);
    pool.close().await;
    let _ = std::fs::remove_dir_all(directory);
}

#[tokio::test]
async fn a_database_without_a_pi_login_migrates_cleanly() {
    let directory = std::env::temp_dir().join(format!("hulahoop-0044-none-{}", Uuid::now_v7()));
    let pool = before_removal(&directory).await;
    store(&pool, "claude_code", "api_key").await;
    let chosen = agent(&pool, Some("claude-api")).await;

    sqlx::migrate!("./migrations").run(&pool).await.unwrap();

    let applied: Option<i64> =
        sqlx::query_scalar("select version from _sqlx_migrations where version = ? and success")
            .bind(REMOVED_IN)
            .fetch_optional(&pool)
            .await
            .unwrap();
    assert_eq!(applied, Some(REMOVED_IN), "migration 0044 ran");
    let count: i64 = sqlx::query_scalar("select count(*) from connectors")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 1);
    assert_eq!(
        connector_of(&pool, chosen).await.as_deref(),
        Some("claude-api")
    );
    pool.close().await;
    let _ = std::fs::remove_dir_all(directory);
}

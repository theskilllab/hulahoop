//! Migration 0045 drops `skills.builtin`. Before it does, it removes the one
//! row the flag was still needed to recognise: the run contract stored as a
//! skill, in a workspace that has house rules of its own.

use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions};
use std::str::FromStr;
use std::{env, fs, path};
use uuid::Uuid;

/// The first migration without the flag.
const REMOVED_IN: i64 = 45;

/// A database migrated up to, not including, [`REMOVED_IN`].
async fn before_removal(directory: &path::Path) -> SqlitePool {
    fs::create_dir_all(directory).unwrap();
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

async fn skill(pool: &SqlitePool, workspace: Uuid, name: &str, builtin: i64) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("insert into skills (id, workspace_id, name, description, source, builtin, created_at, updated_at) values (?,?,?,'','body',?,'2026-01-01','2026-01-01')")
        .bind(id).bind(workspace).bind(name).bind(builtin)
        .execute(pool).await.unwrap();
    sqlx::query("insert into agent_skills (agent_id, skill_id) values (?, ?)")
        .bind(Uuid::now_v7())
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    id
}

async fn names(pool: &SqlitePool, workspace: Uuid) -> Vec<String> {
    sqlx::query_scalar("select name from skills where workspace_id = ? order by name")
        .bind(workspace)
        .fetch_all(pool)
        .await
        .unwrap()
}

async fn links(pool: &SqlitePool, skill: Uuid) -> i64 {
    sqlx::query_scalar("select count(*) from agent_skills where skill_id = ?")
        .bind(skill)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn the_built_in_contract_goes_only_where_house_rules_replaced_it() {
    let directory = env::temp_dir().join(format!("hulahoop-0045-{}", Uuid::now_v7()));
    let pool = before_removal(&directory).await;
    // House rules of its own, and the old built-in contract: the contract goes.
    let replaced = Uuid::now_v7();
    skill(&pool, replaced, "house-rules", 0).await;
    let gone = skill(&pool, replaced, "run-contract", 1).await;
    // No house rules yet: the server still turns this row into them at start.
    let waiting = Uuid::now_v7();
    let kept = skill(&pool, waiting, "run-contract", 1).await;
    // A person's own skill that happens to carry the name.
    let theirs = Uuid::now_v7();
    skill(&pool, theirs, "house-rules", 0).await;
    let own = skill(&pool, theirs, "run-contract", 0).await;

    sqlx::migrate!("./migrations").run(&pool).await.unwrap();

    assert_eq!(names(&pool, replaced).await, ["house-rules"]);
    assert_eq!(links(&pool, gone).await, 0);
    assert_eq!(names(&pool, waiting).await, ["run-contract"]);
    assert_eq!(links(&pool, kept).await, 1);
    assert_eq!(names(&pool, theirs).await, ["house-rules", "run-contract"]);
    assert_eq!(links(&pool, own).await, 1);
    let columns: Vec<String> = sqlx::query_scalar("select name from pragma_table_info('skills')")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert!(!columns.contains(&"builtin".to_string()));
    pool.close().await;
    let _ = fs::remove_dir_all(directory);
}

#[tokio::test]
async fn a_database_with_no_skills_migrates() {
    let directory = env::temp_dir().join(format!("hulahoop-0045-none-{}", Uuid::now_v7()));
    let pool = before_removal(&directory).await;
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    pool.close().await;
    let _ = fs::remove_dir_all(directory);
}

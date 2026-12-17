//! Done-when 3 ("is a migration waiting"): `schema_version` counts both kinds
//! of migration in the one order, says how many are waiting, and is ahead
//! when either table holds one this binary lacks.
//!
//! These tests are about migrating: the released side runs the SQL
//! migrations by hand.

use hulahoop_core::contract;
use hulahoop_migration::{names, Migrator};
use hulahoop_server::db::{migrations, schema_version, Db};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::{env, fs};
use uuid::Uuid;

fn scratch(tag: &str) -> PathBuf {
    let dir = env::temp_dir().join(format!("hulahoop-waiting-{tag}-{}", Uuid::now_v7()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn sql_count() -> i64 {
    migrations().iter().count() as i64
}

/// A data directory as every released version leaves it.
async fn released(dir: &Path) {
    let file = contract::database_file(dir);
    let options = SqliteConnectOptions::from_str(&format!("sqlite://{}", file.display()))
        .unwrap()
        .create_if_missing(true)
        .foreign_keys(false);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .unwrap();
    migrations().run(&pool).await.expect("the SQL migrations");
    pool.close().await;
}

#[tokio::test]
async fn a_released_database_has_the_seaorm_migrations_waiting() {
    let dir = scratch("released");
    released(&dir).await;
    let seaorm = names::<Migrator>();
    assert!(!seaorm.is_empty(), "the crate starts with one migration");

    let version = schema_version(&dir).await.unwrap().expect("a database");

    assert_eq!(version.applied, sql_count());
    assert_eq!(version.waiting, seaorm.len() as i64);
    assert!(!version.ahead);
    let newest_sql = migrations().iter().map(|m| m.version).max().unwrap();
    assert_eq!(version.newest_applied, Some(newest_sql.to_string()));
    assert_eq!(
        version.newest_known,
        *seaorm.last().unwrap(),
        "SeaORM's come last"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn an_opened_database_has_nothing_waiting() {
    let dir = scratch("opened");
    let db = Db::open(&dir).await.unwrap();
    db.pool.close().await;
    let seaorm = names::<Migrator>();

    let version = schema_version(&dir).await.unwrap().expect("a database");

    assert_eq!(version.applied, sql_count() + seaorm.len() as i64);
    assert_eq!(version.waiting, 0);
    assert!(!version.ahead);
    assert_eq!(
        version.newest_applied.as_deref(),
        seaorm.last().map(String::as_str)
    );
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_seaorm_migration_this_binary_lacks_is_ahead() {
    let dir = scratch("ahead");
    let db = Db::open(&dir).await.unwrap();
    sqlx::query("insert into seaql_migrations (version, applied_at) values ('m29991231_000001_from_a_newer_binary', 0)")
        .execute(&db.pool)
        .await
        .unwrap();
    db.pool.close().await;

    let version = schema_version(&dir).await.unwrap().expect("a database");

    assert!(version.ahead, "a newer binary's migration is not noticed");
    assert_eq!(version.waiting, 0);
    let _ = fs::remove_dir_all(&dir);
}

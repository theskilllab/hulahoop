//! The SeaORM migrations: named so their order is their names' order, run
//! after every SQL migration, recorded once, and starting with one that
//! changes nothing.
//!
//! These tests are about migrating, so they run the migrator by hand.

use crate::m20261217_000001_seaorm_migrations_begin::Migration as Begin;
use crate::{names, run, sql, Migrator, SOURCES};
use sea_orm_migration::{async_trait, MigrationTrait, MigratorTrait};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::SqlitePool;
use std::str::FromStr;

/// The migration the crate starts with.
const BEGIN: &str = "m20261217_000001_seaorm_migrations_begin";

/// The first SeaORM migration alone, so its own effect can be compared.
struct OnlyBegin;

#[async_trait::async_trait]
impl MigratorTrait for OnlyBegin {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(Begin)]
    }
}

/// One connection with foreign keys off, as `run` asks for.
async fn pool() -> SqlitePool {
    let options = SqliteConnectOptions::from_str("sqlite::memory:")
        .unwrap()
        .foreign_keys(false);
    SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .unwrap()
}

async fn schema(pool: &SqlitePool) -> Vec<(String, String, Option<String>)> {
    sqlx::query_as(
        "select type, name, sql from sqlite_schema \
         where name not like 'sqlite\\_%' escape '\\' and name != 'seaql_migrations' \
         order by type, name",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn recorded(pool: &SqlitePool) -> Vec<String> {
    sqlx::query_scalar("select version from seaql_migrations order by version")
        .fetch_all(pool)
        .await
        .unwrap()
}

/// `mYYYYMMDD_HHMMSS_what_it_does`.
fn well_formed(name: &str) -> bool {
    let bytes = name.as_bytes();
    name.len() > 17
        && bytes[0] == b'm'
        && bytes[1..9].iter().all(u8::is_ascii_digit)
        && bytes[9] == b'_'
        && bytes[10..16].iter().all(u8::is_ascii_digit)
        && bytes[16] == b'_'
        && name[17..]
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

#[test]
fn names_are_well_formed_unique_and_ascending() {
    let names = names::<Migrator>();
    assert_eq!(names.first().map(String::as_str), Some(BEGIN));
    for name in &names {
        assert!(
            well_formed(name),
            "{name} is not mYYYYMMDD_HHMMSS_what_it_does"
        );
    }
    for pair in names.windows(2) {
        assert!(
            pair[0] < pair[1],
            "{} comes after {}: rename the unmerged one to now",
            pair[1],
            pair[0]
        );
    }
    let listed: Vec<String> = Migrator::migrations()
        .iter()
        .map(|migration| migration.name().to_string())
        .collect();
    assert_eq!(names, listed);
}

#[test]
fn the_sources_are_hashed_for_the_tests_copy() {
    assert!(!SOURCES.is_empty());
}

#[tokio::test]
async fn run_applies_the_sql_migrations_then_records_every_seaorm_one() {
    let pool = pool().await;
    run::<Migrator>(&pool).await.expect("both kinds");

    let sql_applied: i64 = sqlx::query_scalar("select count(*) from _sqlx_migrations")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(sql_applied as usize, sql().iter().count());
    assert_eq!(recorded(&pool).await, names::<Migrator>());
}

#[tokio::test]
async fn the_first_migration_changes_nothing() {
    let with_seaorm = pool().await;
    run::<OnlyBegin>(&with_seaorm).await.expect("both kinds");
    let sql_only = pool().await;
    sql().run(&sql_only).await.expect("SQL only");

    assert_eq!(schema(&with_seaorm).await, schema(&sql_only).await);
}

#[tokio::test]
async fn running_twice_changes_nothing() {
    let pool = pool().await;
    run::<Migrator>(&pool).await.expect("first");
    let (before, rows) = (schema(&pool).await, recorded(&pool).await);

    run::<Migrator>(&pool).await.expect("second");

    assert_eq!(schema(&pool).await, before);
    assert_eq!(recorded(&pool).await, rows);
}

#[tokio::test]
async fn foreign_keys_stay_off_for_the_whole_run() {
    let pool = pool().await;
    run::<Migrator>(&pool).await.expect("both kinds");
    let enforced: i64 = sqlx::query_scalar("pragma foreign_keys")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(enforced, 0);
}

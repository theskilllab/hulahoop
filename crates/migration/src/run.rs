//! Runs both kinds of migration in the one order.

use crate::sql;
use anyhow::Context;
use sea_orm_migration::sea_orm::{DatabaseConnection, SqlxSqliteConnector, TransactionTrait};
use sea_orm_migration::MigratorTrait;
use sqlx::SqlitePool;

/// Applies every SQL migration, then every pending SeaORM migration of `M`,
/// each in a transaction of its own.
///
/// `pool` must hold one connection with foreign keys off. Inside a
/// transaction SQLite ignores `PRAGMA foreign_keys`, so a migration that
/// rebuilds a parent table would otherwise cascade into its children; and
/// with one connection the pragma holds for every statement. The caller
/// checks the foreign keys afterwards and takes the backup before.
///
/// `run` owns each SeaORM migration's transaction rather than leaving it to
/// the migration: on SQLite, sea-orm-migration runs one without a
/// transaction unless the migration asks, and a forgotten request would leave
/// a failed migration half applied.
pub async fn run<M: MigratorTrait>(pool: &SqlitePool) -> anyhow::Result<()> {
    sql().run(pool).await.context("running migrations")?;
    let orm = SqlxSqliteConnector::from_sqlx_sqlite_pool(pool.clone());
    while apply_next::<M>(&orm).await? {}
    Ok(())
}

/// Applies the oldest pending SeaORM migration and records it, in one
/// transaction. `false` when none is pending.
async fn apply_next<M: MigratorTrait>(orm: &DatabaseConnection) -> anyhow::Result<bool> {
    let txn = orm.begin().await.context("starting a migration")?;
    M::install(&txn)
        .await
        .context("creating seaql_migrations")?;
    let pending = M::get_pending_migrations(&txn)
        .await
        .context("the database holds a migration this binary does not have")?;
    let Some(next) = pending.first() else {
        txn.commit().await.context("finishing the migrations")?;
        return Ok(false);
    };
    let name = next.name().to_string();
    // Dropping `txn` on an error rolls the migration back.
    M::up(&txn, Some(1))
        .await
        .with_context(|| format!("running migration {name}"))?;
    txn.commit()
        .await
        .with_context(|| format!("committing migration {name}"))?;
    Ok(true)
}

/// The SeaORM migrations' names, oldest first.
pub fn names<M: MigratorTrait>() -> Vec<String> {
    M::migrations()
        .iter()
        .map(|migration| migration.name().to_string())
        .collect()
}

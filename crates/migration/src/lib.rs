//! The database's migrations, in one order: every SQL migration from the
//! closed folder `crates/server/migrations`, then every SeaORM migration
//! listed in [`Migrator`]. The server and the entity generator both go
//! through [`run`], so they cannot disagree about it.

mod m20261217_000001_seaorm_migrations_begin;
mod m20261218_214241_pull_request_reruns;
mod m20261221_112217_push_devices;
mod run;
mod sql;

pub use run::{names, run};
/// The migration DSL, so a crate writing test migrations needs no second
/// dependency line that could drift from this one.
pub use sea_orm_migration;
pub use sql::sql;

use sea_orm_migration::{async_trait, MigrationTrait, MigratorTrait};

/// A hash of this crate's sources, which keys the tests' migrated copy of the
/// database: a SeaORM migration carries no checksum of its own.
pub const SOURCES: &str = env!("HULAHOOP_MIGRATION_SOURCES");

/// The SeaORM migrations, oldest first. A new one is appended; none is ever
/// removed, reordered or edited once merged.
pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(m20261217_000001_seaorm_migrations_begin::Migration),
            Box::new(m20261218_214241_pull_request_reruns::Migration),
            Box::new(m20261221_112217_push_devices::Migration),
        ]
    }
}

#[cfg(test)]
mod tests;

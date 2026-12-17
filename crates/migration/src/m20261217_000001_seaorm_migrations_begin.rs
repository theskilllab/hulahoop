//! The first SeaORM migration changes nothing. Applying it gives every
//! database `seaql_migrations` with a row, so the first upgrade through this
//! path proves it before any table depends on it.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
}

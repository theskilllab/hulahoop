//! The workflow runs a person asked GitHub to run again from the app, one row
//! per run. GitHub drops a failed check from its list a few seconds before the
//! re-run's check arrives; while a row is here, a reading that shows nothing
//! wrong is stored as running instead.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table("pull_request_reruns")
                    .col(ColumnDef::new("repo_id").uuid().not_null())
                    .col(ColumnDef::new("number").big_integer().not_null())
                    .col(ColumnDef::new("run_id").big_integer().not_null())
                    .col(ColumnDef::new("head_sha").text().not_null())
                    .col(ColumnDef::new("attempt").big_integer().not_null())
                    .col(ColumnDef::new("asked_at").text().not_null())
                    .primary_key(Index::create().col("repo_id").col("number").col("run_id"))
                    .foreign_key(
                        ForeignKey::create()
                            .from_tbl("pull_request_reruns")
                            .from_col("repo_id")
                            .from_col("number")
                            .to_tbl("pull_requests")
                            .to_col("repo_id")
                            .to_col("number")
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await
    }
}

//! The devices that registered to hear of a workspace's Inbox, one row per
//! push token. A row goes with its session, its person or its workspace: the
//! cascades forget a device at sign-out, expiry and removal.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

fn cascade(
    column: &'static str,
    table: &'static str,
    to: &'static str,
) -> ForeignKeyCreateStatement {
    ForeignKey::create()
        .from_tbl("push_devices")
        .from_col(column)
        .to_tbl(table)
        .to_col(to)
        .on_delete(ForeignKeyAction::Cascade)
        .to_owned()
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table("push_devices")
                    .col(ColumnDef::new("id").uuid().not_null().primary_key())
                    .col(ColumnDef::new("session_hash").text().not_null())
                    .col(ColumnDef::new("user_id").uuid().not_null())
                    .col(ColumnDef::new("workspace_id").uuid().not_null())
                    .col(ColumnDef::new("platform").text().not_null())
                    .col(ColumnDef::new("token").text().not_null())
                    .col(ColumnDef::new("environment").text().null())
                    .col(ColumnDef::new("sound").boolean().not_null().default(true))
                    .col(ColumnDef::new("created_at").text().not_null())
                    .col(ColumnDef::new("updated_at").text().not_null())
                    .foreign_key(&mut cascade("session_hash", "sessions", "token_hash"))
                    .foreign_key(&mut cascade("user_id", "users", "id"))
                    .foreign_key(&mut cascade("workspace_id", "workspaces", "id"))
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("push_devices_token")
                    .table("push_devices")
                    .col("platform")
                    .col("token")
                    .unique()
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("push_devices_workspace")
                    .table("push_devices")
                    .col("workspace_id")
                    .to_owned(),
            )
            .await
    }
}

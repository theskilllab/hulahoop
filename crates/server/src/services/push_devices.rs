//! The devices that hear of a workspace's Inbox through the push relay. A
//! device registers itself with its session; the session's end, its person's
//! removal and its workspace's deletion forget it through the schema's cascades.

use crate::db::{now_rfc3339, Db};
use anyhow::Result;
use hulahoop_entity::prelude::{PushDevices, WorkspaceMembers};
use hulahoop_entity::push_devices::{ActiveModel, Column};
use hulahoop_entity::workspace_members;
use sea_orm::sea_query::{Expr, ExprTrait, OnConflict, Query};
use sea_orm::ActiveValue::Set;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect};
use uuid::Uuid;

mod rows;

pub use rows::PushDevice;

/// A device as `PUT /auth/device` hands it over.
pub struct NewDevice<'a> {
    pub session_hash: &'a str,
    pub user_id: Uuid,
    pub workspace_id: Uuid,
    pub platform: &'a str,
    pub token: &'a str,
    pub environment: Option<&'a str>,
    pub sound: bool,
}

/// Every read and write of a push device. It holds the database.
pub struct PushDeviceService<'a> {
    db: &'a Db,
}

impl<'a> PushDeviceService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// Stores the device; a token already known moves to this session,
    /// person and workspace, so one phone is one row however often it asks.
    pub async fn register(&self, device: NewDevice<'_>) -> Result<()> {
        let now = now_rfc3339();
        let row = ActiveModel {
            id: Set(Uuid::now_v7()),
            session_hash: Set(device.session_hash.to_string()),
            user_id: Set(device.user_id),
            workspace_id: Set(device.workspace_id),
            platform: Set(device.platform.to_string()),
            token: Set(device.token.to_string()),
            environment: Set(device.environment.map(str::to_string)),
            sound: Set(device.sound),
            created_at: Set(now.clone()),
            updated_at: Set(now),
        };
        let moved = [
            Column::SessionHash,
            Column::UserId,
            Column::WorkspaceId,
            Column::Environment,
            Column::Sound,
            Column::UpdatedAt,
        ];
        PushDevices::insert(row)
            .on_conflict(
                OnConflict::columns([Column::Platform, Column::Token])
                    .update_columns(moved)
                    .to_owned(),
            )
            .exec_without_returning(&self.db.orm)
            .await?;
        Ok(())
    }

    /// The workspace's devices whose person is still one of its members,
    /// oldest first.
    pub async fn of_workspace(&self, workspace_id: Uuid) -> Result<Vec<PushDevice>> {
        let member = Query::select()
            .expr(Expr::val(1))
            .from(WorkspaceMembers)
            .and_where(
                Expr::col((WorkspaceMembers, workspace_members::Column::UserId))
                    .equals((PushDevices, Column::UserId)),
            )
            .and_where(
                Expr::col((WorkspaceMembers, workspace_members::Column::WorkspaceId))
                    .equals((PushDevices, Column::WorkspaceId)),
            )
            .to_owned();
        let rows = PushDevices::find()
            .filter(Column::WorkspaceId.eq(workspace_id))
            .filter(Expr::exists(member))
            .order_by_asc(Column::CreatedAt)
            .order_by_asc(Column::Id)
            .all(&self.db.orm)
            .await?;
        Ok(rows.into_iter().map(PushDevice::from).collect())
    }

    /// Every workspace some device hears.
    pub async fn workspaces(&self) -> Result<Vec<Uuid>> {
        Ok(PushDevices::find()
            .select_only()
            .column(Column::WorkspaceId)
            .distinct()
            .into_tuple()
            .all(&self.db.orm)
            .await?)
    }

    /// Forgets a device the relay said is no longer there.
    pub async fn forget(&self, id: Uuid) -> Result<()> {
        PushDevices::delete_by_id(id).exec(&self.db.orm).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;

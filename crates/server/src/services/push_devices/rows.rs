//! A `push_devices` row as the server uses it.

use hulahoop_entity::push_devices::Model;
use uuid::Uuid;

/// A device that hears of a workspace's Inbox.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PushDevice {
    pub id: Uuid,
    pub user_id: Uuid,
    pub workspace_id: Uuid,
    pub platform: String,
    pub token: String,
    pub environment: Option<String>,
    pub sound: bool,
}

impl From<Model> for PushDevice {
    fn from(row: Model) -> Self {
        Self {
            id: row.id,
            user_id: row.user_id,
            workspace_id: row.workspace_id,
            platform: row.platform,
            token: row.token,
            environment: row.environment,
            sound: row.sound,
        }
    }
}

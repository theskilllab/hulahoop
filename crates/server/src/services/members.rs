//! Members: which people belong to a workspace, and as what.
//!
//! This is storage. Who may change a membership is decided in `auth`; the
//! one rule kept here is the one that has to be part of the write itself:
//! a workspace never loses its last owner.

use crate::db::Db;
use crate::model::WorkspaceMember;
use anyhow::Result;
use sqlx::{AssertSqlSafe, SqliteConnection};
use uuid::Uuid;

/// True for a row that is not the workspace's last owner. It is part of the
/// same statement that changes or removes the row, so two demotions at once
/// cannot both see "another owner exists". It binds the workspace and the
/// user again, after the statement's own.
const NOT_LAST_OWNER: &str = "(role != 'owner' or exists (select 1 from workspace_members \
     where workspace_id = ? and role = 'owner' and user_id != ?))";

/// Every read and write of a membership. It holds the database; what it
/// returns is plain data.
pub struct MemberService<'a> {
    db: &'a Db,
}

impl<'a> MemberService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// A person's role in a workspace, or `None` when they are not in it.
    pub async fn role(&self, workspace_id: Uuid, user_id: Uuid) -> Result<Option<String>> {
        Ok(sqlx::query_scalar(
            "select role from workspace_members where workspace_id = ? and user_id = ?",
        )
        .bind(workspace_id)
        .bind(user_id)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// Whether a person is in a workspace.
    pub async fn is_member(&self, workspace_id: Uuid, user_id: Uuid) -> Result<bool> {
        Ok(sqlx::query_scalar(
            "select exists (select 1 from workspace_members where workspace_id = ? and user_id = ?)",
        )
        .bind(workspace_id)
        .bind(user_id)
        .fetch_one(&self.db.pool)
        .await?)
    }

    /// The same question on a connection the caller holds, for code that runs
    /// without a `Db`: the change feed, which is part of opening one.
    pub async fn is_member_in(
        connection: &mut SqliteConnection,
        workspace_id: Uuid,
        user_id: Uuid,
    ) -> Result<bool> {
        Ok(sqlx::query_scalar(
            "select exists (select 1 from workspace_members where workspace_id = ? and user_id = ?)",
        )
        .bind(workspace_id)
        .bind(user_id)
        .fetch_one(connection)
        .await?)
    }

    /// A workspace's members with their names, by name.
    pub async fn list(&self, workspace_id: Uuid) -> Result<Vec<WorkspaceMember>> {
        Ok(sqlx::query_as::<_, WorkspaceMember>(
            "select m.user_id, u.name, u.email, m.role from workspace_members m join users u on u.id = m.user_id where m.workspace_id = ? order by u.name",
        )
        .bind(workspace_id)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// Make a person an owner of a workspace they are not yet in. Someone
    /// already in it keeps the role they have.
    pub async fn add_owner(&self, workspace_id: Uuid, user_id: Uuid) -> Result<()> {
        sqlx::query("insert or ignore into workspace_members (workspace_id, user_id, role) values (?, ?, 'owner')")
            .bind(workspace_id)
            .bind(user_id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Bring a person into a workspace inside the transaction that signs them
    /// up. Someone already in it is promoted when `role` is `owner` and
    /// otherwise left as they are: joining never lowers a role.
    pub async fn join_in(
        connection: &mut SqliteConnection,
        workspace_id: Uuid,
        user_id: Uuid,
        role: &str,
    ) -> Result<()> {
        sqlx::query(
            "insert into workspace_members (workspace_id, user_id, role) values (?, ?, ?) \
             on conflict (workspace_id, user_id) do update set role = excluded.role \
             where excluded.role = 'owner'",
        )
        .bind(workspace_id)
        .bind(user_id)
        .bind(role)
        .execute(connection)
        .await?;
        Ok(())
    }

    /// Change a member's role. Returns `false` when nothing changed: the
    /// person is not a member, or the change would leave the workspace with
    /// no owner. Making an owner an owner again counts as a change.
    pub async fn set_role(&self, workspace_id: Uuid, user_id: Uuid, role: &str) -> Result<bool> {
        let changed = sqlx::query(AssertSqlSafe(format!(
            "update workspace_members set role = ? where workspace_id = ? and user_id = ? \
             and (? = 'owner' or {NOT_LAST_OWNER})"
        )))
        .bind(role)
        .bind(workspace_id)
        .bind(user_id)
        .bind(role)
        .bind(workspace_id)
        .bind(user_id)
        .execute(&self.db.pool)
        .await?;
        Ok(changed.rows_affected() > 0)
    }

    /// Take a person out of a workspace. Returns `false` when nothing
    /// changed: they are not a member, or they are its last owner.
    pub async fn remove(&self, workspace_id: Uuid, user_id: Uuid) -> Result<bool> {
        let removed = sqlx::query(AssertSqlSafe(format!(
            "delete from workspace_members where workspace_id = ? and user_id = ? and {NOT_LAST_OWNER}"
        )))
        .bind(workspace_id)
        .bind(user_id)
        .bind(workspace_id)
        .bind(user_id)
        .execute(&self.db.pool)
        .await?;
        Ok(removed.rows_affected() > 0)
    }
}

#[cfg(test)]
mod tests;

//! Members: which people belong to a workspace, and as what.
//!
//! This is storage. Who may change a membership is decided in `auth`; the
//! one rule kept here is the one that has to be part of the write itself:
//! a workspace never loses its last owner.

use crate::db::Db;
use crate::model::WorkspaceMember;
use anyhow::Result;
use hulahoop_entity::prelude::WorkspaceMembers;
use hulahoop_entity::users::Column as UserColumn;
use hulahoop_entity::workspace_members::{ActiveModel, Column, Relation};
use sea_orm::sea_query::{Alias, Expr, ExprTrait, IntoColumnRef, OnConflict, Query};
use sea_orm::ActiveValue::Set;
use sea_orm::{
    ColumnTrait, Condition, ConnectionTrait, EntityTrait, JoinType, PaginatorTrait, QueryFilter,
    QueryOrder, QuerySelect, RelationTrait,
};
use uuid::Uuid;

/// True when `user` (a table-qualified `user_id` column of the outer query)
/// belongs to some workspace. A person in no workspace has no access,
/// whatever they still hold.
pub(crate) fn in_some_workspace(user: impl IntoColumnRef) -> Expr {
    Expr::exists(
        Query::select()
            .expr(Expr::val(1))
            .from(WorkspaceMembers)
            .and_where(Expr::col((WorkspaceMembers, Column::UserId)).equals(user))
            .to_owned(),
    )
}

/// True for a row that is not the workspace's last owner. It is part of the
/// same statement that changes or removes the row, so two demotions at once
/// cannot both see "another owner exists". The inner rows are aliased
/// `other` so they cannot be mistaken for the row being written.
fn not_last_owner(workspace_id: Uuid, user_id: Uuid) -> Condition {
    let other = Alias::new("other");
    let another_owner = Query::select()
        .expr(Expr::val(1))
        .from_as(WorkspaceMembers, other.clone())
        .and_where(Expr::col((other.clone(), Column::WorkspaceId)).eq(workspace_id))
        .and_where(Expr::col((other.clone(), Column::Role)).eq("owner"))
        .and_where(Expr::col((other, Column::UserId)).ne(user_id))
        .to_owned();
    Condition::any()
        .add(Column::Role.ne("owner"))
        .add(Expr::exists(another_owner))
}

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
        Ok(WorkspaceMembers::find_by_id((workspace_id, user_id))
            .select_only()
            .column(Column::Role)
            .into_tuple()
            .one(&self.db.orm)
            .await?)
    }

    /// Whether a person is in a workspace.
    pub async fn is_member(&self, workspace_id: Uuid, user_id: Uuid) -> Result<bool> {
        Self::is_member_in(&self.db.orm, workspace_id, user_id).await
    }

    /// The same question on a connection the caller holds, for code that runs
    /// without a `Db`: the change feed, which is part of opening one.
    pub async fn is_member_in<C: ConnectionTrait>(
        connection: &C,
        workspace_id: Uuid,
        user_id: Uuid,
    ) -> Result<bool> {
        let found = WorkspaceMembers::find_by_id((workspace_id, user_id))
            .count(connection)
            .await?;
        Ok(found > 0)
    }

    /// A workspace's members with their names, by name.
    pub async fn list(&self, workspace_id: Uuid) -> Result<Vec<WorkspaceMember>> {
        let rows: Vec<(Uuid, String, Option<String>, String)> = WorkspaceMembers::find()
            .select_only()
            .column(Column::UserId)
            .column(UserColumn::Name)
            .column(UserColumn::Email)
            .column(Column::Role)
            .join(JoinType::InnerJoin, Relation::Users.def())
            .filter(Column::WorkspaceId.eq(workspace_id))
            .order_by_asc(UserColumn::Name)
            .into_tuple()
            .all(&self.db.orm)
            .await?;
        Ok(rows
            .into_iter()
            .map(|(user_id, name, email, role)| WorkspaceMember {
                user_id,
                name,
                email,
                role,
            })
            .collect())
    }

    /// Make a person an owner of a workspace they are not yet in. Someone
    /// already in it keeps the role they have.
    pub async fn add_owner(&self, workspace_id: Uuid, user_id: Uuid) -> Result<()> {
        let row = membership(workspace_id, user_id, "owner");
        // The primary key is the table's only uniqueness, so this ignores
        // exactly what `insert or ignore` did.
        WorkspaceMembers::insert(row)
            .on_conflict_do_nothing()
            .exec_without_returning(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Bring a person into a workspace inside the transaction that signs them
    /// up. Someone already in it is promoted when `role` is `owner` and
    /// otherwise left as they are: joining never lowers a role.
    pub async fn join_in<C: ConnectionTrait>(
        connection: &C,
        workspace_id: Uuid,
        user_id: Uuid,
        role: &str,
    ) -> Result<()> {
        let promote = OnConflict::columns([Column::WorkspaceId, Column::UserId])
            .update_column(Column::Role)
            .action_and_where(Expr::col((Alias::new("excluded"), Column::Role)).eq("owner"))
            .to_owned();
        // Writing nothing is fine: a member invite on an existing owner.
        WorkspaceMembers::insert(membership(workspace_id, user_id, role))
            .on_conflict(promote)
            .exec_without_returning(connection)
            .await?;
        Ok(())
    }

    /// Change a member's role. Returns `false` when nothing changed: the
    /// person is not a member, or the change would leave the workspace with
    /// no owner. Making an owner an owner again counts as a change.
    pub async fn set_role(&self, workspace_id: Uuid, user_id: Uuid, role: &str) -> Result<bool> {
        let allowed = Condition::any()
            .add(Expr::val(role).eq("owner"))
            .add(not_last_owner(workspace_id, user_id));
        let changed = WorkspaceMembers::update_many()
            .col_expr(Column::Role, Expr::val(role))
            .filter(Column::WorkspaceId.eq(workspace_id))
            .filter(Column::UserId.eq(user_id))
            .filter(allowed)
            .exec(&self.db.orm)
            .await?;
        Ok(changed.rows_affected > 0)
    }

    /// Take a person out of a workspace. Returns `false` when nothing
    /// changed: they are not a member, or they are its last owner.
    pub async fn remove(&self, workspace_id: Uuid, user_id: Uuid) -> Result<bool> {
        let removed = WorkspaceMembers::delete_many()
            .filter(Column::WorkspaceId.eq(workspace_id))
            .filter(Column::UserId.eq(user_id))
            .filter(not_last_owner(workspace_id, user_id))
            .exec(&self.db.orm)
            .await?;
        Ok(removed.rows_affected > 0)
    }
}

fn membership(workspace_id: Uuid, user_id: Uuid, role: &str) -> ActiveModel {
    ActiveModel {
        workspace_id: Set(workspace_id),
        user_id: Set(user_id),
        role: Set(role.to_string()),
    }
}

#[cfg(test)]
mod tests;

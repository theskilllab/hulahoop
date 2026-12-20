//! Users: the people who can sign in to the server.
//!
//! This is storage. A password arrives here already hashed and leaves as the
//! stored hash; hashing and checking are done in `auth`.

use crate::db::{now_rfc3339, Db};
use anyhow::{Context, Result};
use hulahoop_entity::prelude::Users;
use hulahoop_entity::users::{ActiveModel, Column};
use sea_orm::sea_query::Expr;
use sea_orm::ActiveValue::Set;
use sea_orm::{
    ColumnTrait, ConnectionTrait, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder,
    QuerySelect, SqlErr,
};
use uuid::Uuid;

/// What a person is shown as.
pub struct UserName {
    pub name: String,
    pub email: Option<String>,
}

/// The account behind an email address, with its stored password hash. The
/// hash is `None` for an account nobody has set a password on yet.
pub struct Login {
    pub id: Uuid,
    pub password_hash: Option<String>,
}

/// Every read and write of a user. It holds the database; what it returns is
/// plain data.
pub struct UserService<'a> {
    db: &'a Db,
}

impl<'a> UserService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// A person's name and email, or `None` when there is no such user.
    pub async fn find(&self, id: Uuid) -> Result<Option<UserName>> {
        let row: Option<(String, Option<String>)> = Users::find_by_id(id)
            .select_only()
            .columns([Column::Name, Column::Email])
            .into_tuple()
            .one(&self.db.orm)
            .await?;
        Ok(row.map(|(name, email)| UserName { name, email }))
    }

    /// The account that signs in with `email`, as it is stored: lower case.
    pub async fn login(&self, email: &str) -> Result<Option<Login>> {
        let row: Option<(Uuid, Option<String>)> = Users::find()
            .select_only()
            .columns([Column::Id, Column::PasswordHash])
            .filter(Column::Email.eq(email))
            .into_tuple()
            .one(&self.db.orm)
            .await?;
        Ok(row.map(|(id, password_hash)| Login { id, password_hash }))
    }

    /// Whether anybody has a password yet. Until somebody does, the server is
    /// waiting for its owner.
    pub async fn any_with_password(&self) -> Result<bool> {
        let with_password = Users::find()
            .filter(Column::PasswordHash.is_not_null())
            .count(&self.db.orm)
            .await?;
        Ok(with_password > 0)
    }

    /// The oldest user: the machine's own, which is `you` until the setup
    /// link turns it into the first owner. An error when there is no user.
    pub async fn oldest(&self) -> Result<Uuid> {
        let first: Option<Uuid> = Users::find()
            .select_only()
            .column(Column::Id)
            .order_by_asc(Column::CreatedAt)
            .order_by_asc(Column::Id)
            .into_tuple()
            .one(&self.db.orm)
            .await?;
        first.context("the server has no user")
    }

    /// Give an existing user a name, an email and a password, inside the
    /// transaction that spends the setup link.
    pub async fn set_profile_in<C: ConnectionTrait>(
        connection: &C,
        id: Uuid,
        name: &str,
        email: &str,
        password_hash: &str,
    ) -> Result<()> {
        Users::update_many()
            .col_expr(Column::Name, Expr::val(name))
            .col_expr(Column::Email, Expr::val(email))
            .col_expr(Column::PasswordHash, Expr::val(password_hash))
            .filter(Column::Id.eq(id))
            .exec(connection)
            .await?;
        Ok(())
    }

    /// Create a user inside the transaction that signs them up. Returns
    /// `None` when the email already belongs to someone, so the caller can
    /// answer without saying who.
    pub async fn create_in<C: ConnectionTrait>(
        connection: &C,
        name: &str,
        email: &str,
        password_hash: &str,
    ) -> Result<Option<Uuid>> {
        let id = Uuid::now_v7();
        let row = ActiveModel {
            id: Set(id),
            name: Set(name.to_string()),
            email: Set(Some(email.to_string())),
            password_hash: Set(Some(password_hash.to_string())),
            created_at: Set(now_rfc3339()),
        };
        let inserted = Users::insert(row).exec_without_returning(connection).await;
        match inserted {
            Ok(_) => Ok(Some(id)),
            Err(error) if matches!(error.sql_err(), Some(SqlErr::UniqueConstraintViolation(_))) => {
                Ok(None)
            }
            Err(error) => Err(error.into()),
        }
    }
}

#[cfg(test)]
mod tests;

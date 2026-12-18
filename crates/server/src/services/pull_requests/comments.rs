//! Line comments a person wrote on a pull request, kept in Hulahoop until a
//! review sends them to GitHub.

use super::PullRequestService;
use anyhow::Result;
use chrono::{DateTime, Utc};
use hulahoop_entity::prelude::PullRequestComments;
use hulahoop_entity::pull_request_comments::{ActiveModel, Column};
use sea_orm::sea_query::Expr;
use sea_orm::ActiveValue::Set;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder, TransactionTrait};
use uuid::Uuid;

/// A comment waiting to be sent with a review.
pub struct PendingComment {
    pub id: Uuid,
    pub path: String,
    pub line: i64,
    pub side: String,
    pub body: String,
    pub created_at: DateTime<Utc>,
}

impl PullRequestService<'_> {
    /// The comments waiting on one pull request, oldest first.
    pub async fn pending_comments(
        &self,
        repo_id: Uuid,
        number: i64,
    ) -> Result<Vec<PendingComment>> {
        PullRequestComments::find()
            .filter(Column::RepoId.eq(repo_id))
            .filter(Column::Number.eq(number))
            .order_by_asc(Column::CreatedAt)
            .order_by_asc(Column::Id)
            .all(&self.db.orm)
            .await?
            .into_iter()
            .map(PendingComment::try_from)
            .collect()
    }

    /// Keep a comment until a review sends it, under the name of who wrote it.
    pub async fn add_comment(
        &self,
        repo_id: Uuid,
        number: i64,
        comment: &PendingComment,
        author_login: &str,
    ) -> Result<()> {
        let row = ActiveModel {
            id: Set(comment.id),
            repo_id: Set(repo_id),
            number: Set(number),
            path: Set(comment.path.clone()),
            line: Set(comment.line),
            side: Set(comment.side.clone()),
            body: Set(comment.body.clone()),
            author_login: Set(author_login.to_owned()),
            created_at: Set(comment.created_at.to_rfc3339()),
        };
        PullRequestComments::insert(row)
            .exec_without_returning(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Drop one waiting comment. Returns whether there was one.
    pub async fn delete_comment(&self, id: Uuid) -> Result<bool> {
        let done = PullRequestComments::delete_by_id(id)
            .exec(&self.db.orm)
            .await?;
        Ok(done.rows_affected > 0)
    }

    /// Drop the comments a review just carried to GitHub, all or none. One
    /// delete per comment: a single `in` list could pass SQLite's limit on
    /// bound values.
    pub async fn delete_comments(&self, ids: &[Uuid]) -> Result<()> {
        let tx = self.db.orm.begin().await?;
        for id in ids {
            PullRequestComments::delete_by_id(*id).exec(&tx).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Put a person's GitHub name on every waiting comment. They were written
    /// before a token said who "you" is.
    pub async fn name_comments(&self, author_login: &str) -> Result<()> {
        PullRequestComments::update_many()
            .col_expr(Column::AuthorLogin, Expr::val(author_login))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }
}

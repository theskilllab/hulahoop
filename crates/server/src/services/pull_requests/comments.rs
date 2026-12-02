//! Line comments a person wrote on a pull request, kept in Hulahoop until a
//! review sends them to GitHub.

use super::PullRequestService;
use anyhow::Result;
use chrono::{DateTime, Utc};
use uuid::Uuid;

/// A comment waiting to be sent with a review.
#[derive(sqlx::FromRow)]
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
        Ok(sqlx::query_as::<_, PendingComment>(
            "select id, path, line, side, body, created_at from pull_request_comments
              where repo_id = ? and number = ? order by created_at, id",
        )
        .bind(repo_id)
        .bind(number)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// Keep a comment until a review sends it, under the name of who wrote it.
    pub async fn add_comment(
        &self,
        repo_id: Uuid,
        number: i64,
        comment: &PendingComment,
        author_login: &str,
    ) -> Result<()> {
        sqlx::query(
            "insert into pull_request_comments
               (id, repo_id, number, path, line, side, body, author_login, created_at)
             values (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(comment.id)
        .bind(repo_id)
        .bind(number)
        .bind(&comment.path)
        .bind(comment.line)
        .bind(&comment.side)
        .bind(&comment.body)
        .bind(author_login)
        .bind(comment.created_at.to_rfc3339())
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Drop one waiting comment. Returns whether there was one.
    pub async fn delete_comment(&self, id: Uuid) -> Result<bool> {
        let done = sqlx::query("delete from pull_request_comments where id = ?")
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    /// Drop the comments a review just carried to GitHub, all or none.
    pub async fn delete_comments(&self, ids: &[Uuid]) -> Result<()> {
        let mut tx = self.db.pool.begin().await?;
        for id in ids {
            sqlx::query("delete from pull_request_comments where id = ?")
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Put a person's GitHub name on every waiting comment. They were written
    /// before a token said who "you" is.
    pub async fn name_comments(&self, author_login: &str) -> Result<()> {
        sqlx::query("update pull_request_comments set author_login = ?")
            .bind(author_login)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }
}

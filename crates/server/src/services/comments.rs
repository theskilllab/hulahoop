//! Comments on a task: what people, agents and the server said, in order.

use crate::db::{now_rfc3339, Db};
use crate::model::Comment;
use anyhow::{anyhow, Result};
use sqlx::{AssertSqlSafe, SqliteConnection};
use uuid::Uuid;

/// A comment to store.
pub struct NewComment<'a> {
    pub issue_id: Uuid,
    /// `human`, `agent` or `server`.
    pub author_type: &'a str,
    pub author_id: Option<&'a str>,
    pub body: &'a str,
    pub pinned: bool,
    /// The run that wrote it, when one did.
    pub run_id: Option<Uuid>,
    /// The comment this one answers, when it resumes a blocked task.
    pub answers: Option<Uuid>,
    /// The comment this one replies to, when it is an agent's first words of
    /// a turn that comment started.
    pub replies: Option<Uuid>,
}

/// A comment as it is handed to an agent or an MCP client. `created_at` is
/// the stored text, because those readers pass it back as `since` and it has
/// to compare equal to what the database holds.
#[derive(sqlx::FromRow)]
pub struct Said {
    pub id: Uuid,
    pub author_type: String,
    pub author_id: Option<String>,
    pub body: String,
    pub pinned: bool,
    pub created_at: String,
    /// The comment this one replies to, when it is an agent's first words.
    pub replies_to_comment_id: Option<Uuid>,
}

const SAID: &str = "id, author_type, author_id, body, pinned, created_at, replies_to_comment_id";

/// Every read and write of a comment. It holds the database; what it
/// returns is plain data.
pub struct CommentService<'a> {
    db: &'a Db,
}

impl<'a> CommentService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// One comment by id, or `None` when it is gone.
    pub async fn find(&self, id: Uuid) -> Result<Option<Comment>> {
        Ok(
            sqlx::query_as::<_, Comment>("select * from comments where id = ?")
                .bind(id)
                .fetch_optional(&self.db.pool)
                .await?,
        )
    }

    /// One comment by id. A missing one is an error.
    pub async fn get(&self, id: Uuid) -> Result<Comment> {
        self.find(id)
            .await?
            .ok_or_else(|| anyhow!("comment {id} not found"))
    }

    /// When a comment was stored, as the text the database holds.
    pub async fn created_at(&self, id: Uuid) -> Result<String> {
        Ok(
            sqlx::query_scalar("select created_at from comments where id = ?")
                .bind(id)
                .fetch_one(&self.db.pool)
                .await?,
        )
    }

    /// A task's whole thread. Comments stored in the same instant keep the order
    /// they were stored in.
    pub async fn thread(&self, issue_id: Uuid, newest_first: bool) -> Result<Vec<Comment>> {
        let order = if newest_first {
            "created_at desc, rowid desc"
        } else {
            "created_at, rowid"
        };
        Ok(sqlx::query_as::<_, Comment>(AssertSqlSafe(format!(
            "select * from comments where issue_id = ? order by {order}"
        )))
        .bind(issue_id)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// A task's comments after `since`, oldest first; all of them when `since`
    /// is `None`.
    pub async fn since(&self, issue_id: Uuid, since: Option<&str>) -> Result<Vec<Said>> {
        Ok(sqlx::query_as::<_, Said>(AssertSqlSafe(format!(
            "select {SAID} from comments
          where issue_id = ? and julianday(created_at) > coalesce(julianday(?), 0)
          order by julianday(created_at), rowid"
        )))
        .bind(issue_id)
        .bind(since)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// What people and Lumi wrote on a task after `since`, newest first, at most
    /// `limit`. Agents' and the server's own comments are left out: a turn is
    /// handed these as what changed the brief.
    pub async fn from_people_since(
        &self,
        issue_id: Uuid,
        since: Option<&str>,
        limit: i64,
    ) -> Result<Vec<Said>> {
        Ok(sqlx::query_as::<_, Said>(AssertSqlSafe(format!(
            "select {SAID} from comments
          where issue_id = ?
            and (author_type = 'human' or author_id = 'lumi')
            and julianday(created_at) > coalesce(julianday(?), 0)
          order by julianday(created_at) desc, rowid desc limit ?"
        )))
        .bind(issue_id)
        .bind(since)
        .bind(limit)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// The last `limit` comments on a task, oldest first.
    pub async fn latest(&self, issue_id: Uuid, limit: i64) -> Result<Vec<Said>> {
        Ok(sqlx::query_as::<_, Said>(AssertSqlSafe(format!(
            "select {SAID} from (select * from comments where issue_id = ?
         order by created_at desc, id desc limit ?) order by created_at, id"
        )))
        .bind(issue_id)
        .bind(limit)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// The newest comment that answers `question`, with the mentions it
    /// carries. A comment written after it that answers nothing does not
    /// replace it.
    pub async fn answer_to(&self, question: Uuid) -> Result<Option<Comment>> {
        Ok(sqlx::query_as::<_, Comment>(
            "select * from comments where answers_comment_id = ? order by created_at desc, rowid desc limit 1",
        )
        .bind(question)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// The agent's reply a run has already posted, if any: a run replies once.
    pub async fn reply_of_run(&self, run_id: Uuid) -> Result<Option<Uuid>> {
        Ok(sqlx::query_scalar(
            "select id from comments where run_id = ? and replies_to_comment_id is not null limit 1",
        )
        .bind(run_id)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// The newest thing a person wrote on a task.
    pub async fn latest_from_a_person(&self, issue_id: Uuid) -> Result<Option<String>> {
        Ok(sqlx::query_scalar(
        "select body from comments where issue_id = ? and author_type = 'human' order by created_at desc limit 1",
    )
    .bind(issue_id)
    .fetch_optional(&self.db.pool)
    .await?)
    }

    /// Whether the server has already said exactly this on the task. A notice
    /// that would repeat on every sweep is posted once.
    pub async fn server_said(&self, issue_id: Uuid, body: &str) -> Result<bool> {
        let said: Option<(Uuid,)> = sqlx::query_as(
        "select id from comments where issue_id = ? and author_type = 'server' and body = ? limit 1",
    )
    .bind(issue_id)
    .bind(body)
    .fetch_optional(&self.db.pool)
    .await?;
        Ok(said.is_some())
    }

    /// Whether any comment on the task starts with `prefix`.
    pub async fn any_starts_with(&self, issue_id: Uuid, prefix: &str) -> Result<bool> {
        let found: i64 = sqlx::query_scalar(
            "select count(*) from comments where issue_id = ? and body like ? || '%'",
        )
        .bind(issue_id)
        .bind(prefix)
        .fetch_one(&self.db.pool)
        .await?;
        Ok(found > 0)
    }

    /// Store a comment and return its id.
    pub async fn add(&self, new: NewComment<'_>) -> Result<Uuid> {
        let mut connection = self.db.pool.acquire().await?;
        Self::add_in(&mut connection, new).await
    }

    /// [`add`] inside a transaction the caller holds, so the comment is stored
    /// or dropped together with the caller's other writes.
    pub async fn add_in(connection: &mut SqliteConnection, new: NewComment<'_>) -> Result<Uuid> {
        let id = Uuid::now_v7();
        sqlx::query("insert into comments (id, issue_id, author_type, author_id, body, pinned, run_id, answers_comment_id, replies_to_comment_id, created_at) values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)")
        .bind(id)
        .bind(new.issue_id)
        .bind(new.author_type)
        .bind(new.author_id)
        .bind(new.body)
        .bind(new.pinned)
        .bind(new.run_id)
        .bind(new.answers)
        .bind(new.replies)
        .bind(now_rfc3339())
        .execute(connection)
        .await?;
        Ok(id)
    }

    /// Record who a comment mentions, as the JSON the `mentions` resolver reads.
    pub async fn set_mentions(&self, id: Uuid, mentions: &str) -> Result<()> {
        sqlx::query("update comments set mentions = ? where id = ?")
            .bind(mentions)
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;

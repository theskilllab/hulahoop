//! A repository's base line and tags as the last fetch reported them.

use crate::db::Db;
use anyhow::Result;
use sqlx::{AssertSqlSafe, QueryBuilder, Sqlite, SqliteConnection};
use uuid::Uuid;

/// Rows per insert, well under SQLite's limit on bound parameters.
const BATCH: usize = 500;

/// One tag as the runner reports it, peeled to its commit.
#[derive(Debug, Clone)]
pub struct RecordedTag {
    pub name: String,
    pub revision: String,
    pub tagged_at: Option<String>,
}

/// Every write of a repository's recorded history.
pub struct ReleaseHistoryService<'a> {
    db: &'a Db,
}

impl<'a> ReleaseHistoryService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// The newest stored line commit and its position.
    pub async fn head(&self, repo_id: Uuid) -> Result<Option<(String, i64)>> {
        Ok(sqlx::query_as(
            "select revision, position from repo_commits where repo_id = ?
             order by position desc limit 1",
        )
        .bind(repo_id)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// Whether the stored line holds `revision`.
    pub async fn holds(&self, repo_id: Uuid, revision: &str) -> Result<bool> {
        self.exists("repo_commits", "revision", repo_id, revision)
            .await
    }

    /// Whether the repository has a tag named `name`, a release or not.
    pub async fn has_tag(&self, repo_id: Uuid, name: &str) -> Result<bool> {
        self.exists("repo_tags", "name", repo_id, name).await
    }

    async fn exists(&self, table: &str, column: &str, repo_id: Uuid, value: &str) -> Result<bool> {
        let query =
            format!("select exists(select 1 from {table} where repo_id = ? and {column} = ?)");
        Ok(sqlx::query_scalar(AssertSqlSafe(query))
            .bind(repo_id)
            .bind(value)
            .fetch_one(&self.db.pool)
            .await?)
    }

    /// Store the line from position `from` on (1 replaces the whole line)
    /// and replace the tags. An append that does not follow the stored head
    /// came from a fetch that started before another one finished; its
    /// commits are skipped and the next fetch repairs the line.
    pub async fn record(
        &self,
        repo_id: Uuid,
        from: i64,
        commits: &[String],
        tags: &[RecordedTag],
    ) -> Result<()> {
        let mut tx = self.db.pool.begin().await?;
        let stored: Option<i64> =
            sqlx::query_scalar("select max(position) from repo_commits where repo_id = ?")
                .bind(repo_id)
                .fetch_one(&mut *tx)
                .await?;
        if from <= 1 || stored == Some(from - 1) {
            replace_line(&mut tx, repo_id, from.max(1), commits).await?;
        }
        replace_tags(&mut tx, repo_id, tags).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Forget the repository's line and tags, for a repository that now
    /// points somewhere else.
    pub async fn clear(&self, repo_id: Uuid) -> Result<()> {
        let mut tx = self.db.pool.begin().await?;
        for table in ["repo_commits", "repo_tags"] {
            sqlx::query(AssertSqlSafe(format!(
                "delete from {table} where repo_id = ?"
            )))
            .bind(repo_id)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }
}

async fn replace_line(
    conn: &mut SqliteConnection,
    repo_id: Uuid,
    from: i64,
    commits: &[String],
) -> Result<()> {
    sqlx::query("delete from repo_commits where repo_id = ? and position >= ?")
        .bind(repo_id)
        .bind(from)
        .execute(&mut *conn)
        .await?;
    let numbered: Vec<(i64, &String)> = (from..).zip(commits).collect();
    for batch in numbered.chunks(BATCH) {
        let mut insert =
            QueryBuilder::<Sqlite>::new("insert into repo_commits (repo_id, position, revision) ");
        insert.push_values(batch, |mut row, (position, revision)| {
            row.push_bind(repo_id)
                .push_bind(*position)
                .push_bind(revision.as_str());
        });
        insert.build().execute(&mut *conn).await?;
    }
    Ok(())
}

async fn replace_tags(
    conn: &mut SqliteConnection,
    repo_id: Uuid,
    tags: &[RecordedTag],
) -> Result<()> {
    sqlx::query("delete from repo_tags where repo_id = ?")
        .bind(repo_id)
        .execute(&mut *conn)
        .await?;
    for batch in tags.chunks(BATCH) {
        let mut insert = QueryBuilder::<Sqlite>::new(
            "insert into repo_tags (repo_id, name, revision, tagged_at) ",
        );
        insert.push_values(batch, |mut row, tag| {
            row.push_bind(repo_id)
                .push_bind(tag.name.as_str())
                .push_bind(tag.revision.as_str())
                .push_bind(tag.tagged_at.as_deref());
        });
        insert.build().execute(&mut *conn).await?;
    }
    Ok(())
}

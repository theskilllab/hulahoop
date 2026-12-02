//! Links between tasks. Two kinds exist: `split_from` ties a task to the one
//! it was split off from, and `after` says a task merges after another.
//!
//! What a split is, when one is made and what its merge order means is
//! decided in `splits.rs`. This holds the table.

use crate::db::{now_rfc3339, Db};
use anyhow::Result;
use async_graphql::SimpleObject;
use sqlx::FromRow;
use uuid::Uuid;

/// A task with the ids of the tasks it reaches through `after` links.
const REACH: &str = "with recursive reach(id) as (
        select linked_id from issue_links where issue_id = ?1 and kind = 'after'
        union
        select l.linked_id from issue_links l join reach r on l.issue_id = r.id where l.kind = 'after'
    )";

/// The same, walking the links backwards.
const REACH_BACK: &str = "with recursive reach(id) as (
        select issue_id from issue_links where linked_id = ?1 and kind = 'after'
        union
        select l.issue_id from issue_links l join reach r on l.linked_id = r.id where l.kind = 'after'
    )";

/// Merged or cancelled: a task that no longer holds anything back.
const SETTLED: &str = "(i.merged_at is not null or i.status = 'cancelled')";

/// Another task in the same split, as the card, the panel and `read_task`
/// read it.
#[derive(Debug, Clone, SimpleObject, FromRow)]
pub struct Sibling {
    pub id: Uuid,
    pub key: String,
    pub title: String,
    pub status: String,
    pub repo_name: Option<String>,
    /// Its place in the merge order, from 1.
    #[sqlx(default)]
    pub merge_order: i64,
    pub pr_number: Option<i64>,
    pub pr_url: Option<String>,
    /// Merged or cancelled: it no longer holds anything back.
    pub settled: bool,
}

/// A member of a split with when its task was filed, as stored. The merge
/// order is not filled in yet.
#[derive(FromRow)]
pub struct Member {
    #[sqlx(flatten)]
    pub sibling: Sibling,
    pub created_at: String,
}

/// Reads and writes of the links between tasks. It holds the database.
pub struct IssueLinkService<'a> {
    db: &'a Db,
}

impl<'a> IssueLinkService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// Link a task to another. Linking twice changes nothing.
    pub async fn link(&self, issue_id: Uuid, linked_id: Uuid, kind: &str, at: &str) -> Result<()> {
        sqlx::query(
            "insert or ignore into issue_links (issue_id, linked_id, kind, created_at) values (?, ?, ?, ?)",
        )
        .bind(issue_id)
        .bind(linked_id)
        .bind(kind)
        .bind(at)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Take a task out of every link. The `after` chain is bridged around it
    /// first, so the task after it still waits on the one before it.
    pub async fn unlink(&self, issue_id: Uuid) -> Result<()> {
        let mut tx = self.db.pool.begin().await?;
        sqlx::query(
            "insert or ignore into issue_links (issue_id, linked_id, kind, created_at)
             select a.issue_id, b.linked_id, 'after', ?2
               from issue_links a join issue_links b
                 on a.linked_id = ?1 and b.issue_id = ?1 and a.kind = 'after' and b.kind = 'after'",
        )
        .bind(issue_id)
        .bind(now_rfc3339())
        .execute(&mut *tx)
        .await?;
        sqlx::query("delete from issue_links where issue_id = ?1 or linked_id = ?1")
            .bind(issue_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// The task this one was split off from.
    pub async fn split_from(&self, issue_id: Uuid) -> Result<Option<Uuid>> {
        Ok(sqlx::query_scalar(
            "select linked_id from issue_links where issue_id = ? and kind = 'split_from' limit 1",
        )
        .bind(issue_id)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// Whether any task was split off from this one.
    pub async fn has_splits(&self, issue_id: Uuid) -> Result<bool> {
        Ok(sqlx::query_scalar(
            "select exists(select 1 from issue_links where linked_id = ? and kind = 'split_from')",
        )
        .bind(issue_id)
        .fetch_one(&self.db.pool)
        .await?)
    }

    /// The task split off from `origin` for a repository, with its key.
    pub async fn split_for_repo(
        &self,
        origin: Uuid,
        repo_id: Uuid,
    ) -> Result<Option<(Uuid, String)>> {
        Ok(sqlx::query_as(
            "select i.id, i.issue_key from issue_links l join issues i on i.id = l.issue_id
              where l.linked_id = ? and l.kind = 'split_from' and i.repo_id = ? limit 1",
        )
        .bind(origin)
        .bind(repo_id)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// The root of a split and every task split off from it.
    pub async fn members(&self, root: Uuid) -> Result<Vec<Member>> {
        Ok(sqlx::query_as::<_, Member>(&format!(
            "select i.id, i.issue_key as key, i.title, i.status, r.name as repo_name,
                    i.pr_number, i.pr_url, {SETTLED} as settled, i.created_at
               from issues i left join repos r on r.id = i.repo_id
              where i.id = ?1
                 or i.id in (select issue_id from issue_links where linked_id = ?1 and kind = 'split_from')"
        ))
        .bind(root)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// Every task an `after` link from this one reaches, in any number of
    /// steps, settled tasks included: the tasks before it (`before`), or
    /// those after it.
    pub async fn reach(&self, issue_id: Uuid, before: bool) -> Result<Vec<Uuid>> {
        let walk = if before { REACH } else { REACH_BACK };
        Ok(
            sqlx::query_scalar(&format!("{walk} select id from reach where id <> ?1"))
                .bind(issue_id)
                .fetch_all(&self.db.pool)
                .await?,
        )
    }

    /// Keys of the unsettled tasks before (`true`) or after (`false`) this
    /// one in the merge order, oldest first.
    pub async fn unsettled_keys(&self, issue_id: Uuid, before: bool) -> Result<Vec<String>> {
        let walk = if before { REACH } else { REACH_BACK };
        Ok(sqlx::query_scalar(&format!(
            "{walk} select i.issue_key from issues i join reach r on r.id = i.id
              where i.id <> ?1 and not {SETTLED} order by i.created_at, i.id"
        ))
        .bind(issue_id)
        .fetch_all(&self.db.pool)
        .await?)
    }
}

#[cfg(test)]
mod tests;

//! Links between tasks. Two kinds exist: `part_of` makes a task a sub-task of
//! another, in a position among its siblings, and `after` says a task starts
//! and merges after another.
//!
//! What a split is and what its merge order means is decided in `splits.rs`,
//! the rules for sub-tasks in `sub_tasks.rs`. This holds the table; the
//! `part_of` side is in `issue_links/sub_tasks.rs`.

use crate::db::{now_rfc3339, Db};
use crate::model::Issue;
use anyhow::Result;
use async_graphql::SimpleObject;
use sqlx::{AssertSqlSafe, FromRow};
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

    /// `issue_id` comes after `linked_id`. Adding it twice changes nothing.
    pub async fn add_after(&self, issue_id: Uuid, linked_id: Uuid, at: &str) -> Result<()> {
        sqlx::query(
            "insert or ignore into issue_links (issue_id, linked_id, kind, created_at) values (?, ?, 'after', ?)",
        )
        .bind(issue_id)
        .bind(linked_id)
        .bind(at)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Remove the link that `issue_id` comes after `linked_id`; whether there
    /// was one.
    pub async fn remove_after(&self, issue_id: Uuid, linked_id: Uuid) -> Result<bool> {
        let done = sqlx::query(
            "delete from issue_links where issue_id = ? and linked_id = ? and kind = 'after'",
        )
        .bind(issue_id)
        .bind(linked_id)
        .execute(&self.db.pool)
        .await?;
        Ok(done.rows_affected() > 0)
    }

    /// The tasks this one has a direct `after` link to (`before`), or those
    /// with one to it, oldest link first, settled tasks included.
    pub async fn direct(&self, issue_id: Uuid, before: bool) -> Result<Vec<Issue>> {
        let (own, other) = if before {
            ("issue_id", "linked_id")
        } else {
            ("linked_id", "issue_id")
        };
        Ok(sqlx::query_as::<_, Issue>(AssertSqlSafe(format!(
            "select i.* from issue_links l join issues i on i.id = l.{other}
              where l.{own} = ? and l.kind = 'after'
              order by l.created_at, i.id"
        )))
        .bind(issue_id)
        .fetch_all(&self.db.pool)
        .await?)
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

    /// The task split off from `origin` for a repository, with its key.
    pub async fn split_for_repo(
        &self,
        origin: Uuid,
        repo_id: Uuid,
    ) -> Result<Option<(Uuid, String)>> {
        Ok(sqlx::query_as(
            "select i.id, i.issue_key from issue_links l join issues i on i.id = l.issue_id
              where l.linked_id = ? and l.kind = 'part_of' and i.repo_id = ? limit 1",
        )
        .bind(origin)
        .bind(repo_id)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// The tasks split off from the root of a split: its sub-tasks. The root
    /// is their parent and has no place in the merge order.
    pub async fn members(&self, root: Uuid) -> Result<Vec<Member>> {
        Ok(sqlx::query_as::<_, Member>(AssertSqlSafe(format!(
            "select i.id, i.issue_key as key, i.title, i.status, r.name as repo_name,
                    i.pr_number, i.pr_url, {SETTLED} as settled, i.created_at
               from issues i left join repos r on r.id = i.repo_id
              where i.id in (select issue_id from issue_links where linked_id = ?1 and kind = 'part_of')"
        )))
        .bind(root)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// Every task an `after` link from this one reaches, in any number of
    /// steps, settled tasks included: the tasks before it (`before`), or
    /// those after it.
    pub async fn reach(&self, issue_id: Uuid, before: bool) -> Result<Vec<Uuid>> {
        let walk = if before { REACH } else { REACH_BACK };
        Ok(sqlx::query_scalar(AssertSqlSafe(format!(
            "{walk} select id from reach where id <> ?1"
        )))
        .bind(issue_id)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// Keys of the unsettled tasks before (`true`) or after (`false`) this
    /// one in the merge order, oldest first.
    pub async fn unsettled_keys(&self, issue_id: Uuid, before: bool) -> Result<Vec<String>> {
        let walk = if before { REACH } else { REACH_BACK };
        Ok(sqlx::query_scalar(AssertSqlSafe(format!(
            "{walk} select i.issue_key from issues i join reach r on r.id = i.id
              where i.id <> ?1 and not {SETTLED} order by i.created_at, i.id"
        )))
        .bind(issue_id)
        .fetch_all(&self.db.pool)
        .await?)
    }
}

mod holds;
mod standing;
mod sub_tasks;

pub(crate) use holds::FAMILY_UNDERWAY;
pub use standing::SubStanding;

#[cfg(test)]
mod tests;

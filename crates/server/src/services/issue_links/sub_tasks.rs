//! The `part_of` side of `issue_links`: which task is a sub-task of which, and
//! in what order. A task has at most one parent, which the database enforces
//! with `issue_links_one_parent`; the other rules are the engine's.

use super::IssueLinkService;
use crate::model::Issue;
use anyhow::Result;
use sqlx::{AssertSqlSafe, FromRow, QueryBuilder, Sqlite};
use uuid::Uuid;

/// A task read with the id of the task it is linked to.
#[derive(FromRow)]
struct LinkedIssue {
    link_owner: Uuid,
    #[sqlx(flatten)]
    issue: Issue,
}

/// The order of a parent's sub-tasks. Positions can have gaps after a detach.
pub(super) const ORDER: &str = "l.position, l.created_at, l.issue_id";

impl IssueLinkService<'_> {
    /// The task this one is a sub-task of.
    pub async fn parent_of(&self, issue_id: Uuid) -> Result<Option<Uuid>> {
        Ok(sqlx::query_scalar(
            "select linked_id from issue_links where issue_id = ? and kind = 'part_of'",
        )
        .bind(issue_id)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// Whether the task has any sub-task.
    pub async fn has_sub_tasks(&self, issue_id: Uuid) -> Result<bool> {
        Ok(sqlx::query_scalar(
            "select exists(select 1 from issue_links where linked_id = ? and kind = 'part_of')",
        )
        .bind(issue_id)
        .fetch_one(&self.db.pool)
        .await?)
    }

    /// Make `child` the last sub-task of `parent`, taking it from the parent
    /// it had. Returns that old parent; `None` when it had none, or had
    /// `parent` already, in which case nothing is written.
    pub async fn place_under(&self, child: Uuid, parent: Uuid, at: &str) -> Result<Option<Uuid>> {
        let mut tx = self.db.pool.begin_with("BEGIN IMMEDIATE").await?;
        let old: Option<Uuid> = sqlx::query_scalar(
            "select linked_id from issue_links where issue_id = ? and kind = 'part_of'",
        )
        .bind(child)
        .fetch_optional(&mut *tx)
        .await?;
        if old == Some(parent) {
            return Ok(None);
        }
        sqlx::query("delete from issue_links where issue_id = ? and kind = 'part_of'")
            .bind(child)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "insert into issue_links (issue_id, linked_id, kind, position, created_at)
             select ?1, ?2, 'part_of', coalesce(max(position) + 1, 0), ?3
               from issue_links where linked_id = ?2 and kind = 'part_of'",
        )
        .bind(child)
        .bind(parent)
        .bind(at)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(old)
    }

    /// Make `child` a sub-task of `parent` right after `sibling`, or last when
    /// `sibling` is not one, and number every sub-task's position again from 0.
    pub async fn place_after(
        &self,
        child: Uuid,
        parent: Uuid,
        sibling: Uuid,
        at: &str,
    ) -> Result<()> {
        let mut tx = self.db.pool.begin_with("BEGIN IMMEDIATE").await?;
        let mut order: Vec<Uuid> = sqlx::query_scalar(AssertSqlSafe(format!(
            "select l.issue_id from issue_links l
              where l.linked_id = ? and l.kind = 'part_of' and l.issue_id != ? order by {ORDER}"
        )))
        .bind(parent)
        .bind(child)
        .fetch_all(&mut *tx)
        .await?;
        let place = order
            .iter()
            .position(|id| *id == sibling)
            .map_or(order.len(), |index| index + 1);
        order.insert(place, child);
        sqlx::query("delete from issue_links where issue_id = ? and kind = 'part_of'")
            .bind(child)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "insert into issue_links (issue_id, linked_id, kind, position, created_at)
             values (?, ?, 'part_of', 0, ?)",
        )
        .bind(child)
        .bind(parent)
        .bind(at)
        .execute(&mut *tx)
        .await?;
        for (position, id) in order.iter().enumerate() {
            sqlx::query(
                "update issue_links set position = ? where issue_id = ? and linked_id = ? and kind = 'part_of'",
            )
            .bind(position as i64)
            .bind(id)
            .bind(parent)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Take `child` out of its parent; returns the parent it had.
    pub async fn detach(&self, child: Uuid) -> Result<Option<Uuid>> {
        Ok(sqlx::query_scalar(
            "delete from issue_links where issue_id = ? and kind = 'part_of' returning linked_id",
        )
        .bind(child)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// Give `parent`'s sub-tasks the positions of `order`, from 0. The caller
    /// has checked that `order` names each sub-task exactly once.
    pub async fn set_order(&self, parent: Uuid, order: &[Uuid]) -> Result<()> {
        let mut tx = self.db.pool.begin_with("BEGIN IMMEDIATE").await?;
        for (position, child) in order.iter().enumerate() {
            sqlx::query(
                "update issue_links set position = ? where issue_id = ? and linked_id = ? and kind = 'part_of'",
            )
            .bind(position as i64)
            .bind(child)
            .bind(parent)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// The ids of `parent`'s sub-tasks, in order.
    pub async fn sub_task_ids(&self, parent: Uuid) -> Result<Vec<Uuid>> {
        Ok(sqlx::query_scalar(AssertSqlSafe(format!(
            "select l.issue_id from issue_links l
              where l.linked_id = ? and l.kind = 'part_of' order by {ORDER}"
        )))
        .bind(parent)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// The sub-tasks of many parents in one query: `(parent id, sub-task)`,
    /// each parent's in order.
    pub async fn sub_tasks_of(&self, parents: &[Uuid]) -> Result<Vec<(Uuid, Issue)>> {
        self.linked(parents, "l.linked_id", "l.issue_id").await
    }

    /// The parents of many sub-tasks in one query: `(sub-task id, parent)`.
    pub async fn parents_of(&self, children: &[Uuid]) -> Result<Vec<(Uuid, Issue)>> {
        self.linked(children, "l.issue_id", "l.linked_id").await
    }

    /// Tasks across `part_of` rows whose `owner` column is one of `ids`, read
    /// from the `other` column, with the owner they belong to.
    async fn linked(&self, ids: &[Uuid], owner: &str, other: &str) -> Result<Vec<(Uuid, Issue)>> {
        if ids.is_empty() {
            return Ok(vec![]);
        }
        let mut query: QueryBuilder<Sqlite> = QueryBuilder::new(format!(
            "select {owner} as link_owner, i.* from issue_links l join issues i on i.id = {other}
              where l.kind = 'part_of' and {owner} in ("
        ));
        let mut list = query.separated(", ");
        for id in ids {
            list.push_bind(*id);
        }
        query.push(format!(") order by {owner}, {ORDER}"));
        let rows: Vec<LinkedIssue> = query.build_query_as().fetch_all(&self.db.pool).await?;
        Ok(rows
            .into_iter()
            .map(|row| (row.link_owner, row.issue))
            .collect())
    }
}

//! What a parent's status is derived from: where each of its sub-tasks
//! stands. The rule is the engine's (`parents/derive.rs`); these are the
//! reads it needs.

use super::sub_tasks::ORDER;
use super::IssueLinkService;
use anyhow::Result;
use sqlx::{AssertSqlSafe, FromRow};
use uuid::Uuid;

/// One sub-task as the derivation reads it.
#[derive(Debug, Clone, PartialEq, Eq, FromRow)]
pub struct SubStanding {
    pub id: Uuid,
    pub issue_key: String,
    pub status: String,
    /// A runner claimed one of its runs. A queued run alone does not count,
    /// as every queued sub-task has one.
    pub worked: bool,
}

impl IssueLinkService<'_> {
    /// Where each of `parent`'s sub-tasks stands, in order, cancelled ones
    /// included.
    pub async fn sub_task_standings(&self, parent: Uuid) -> Result<Vec<SubStanding>> {
        Ok(sqlx::query_as(AssertSqlSafe(format!(
            "select i.id, i.issue_key, i.status,
                    exists(select 1 from runs r where r.issue_id = i.id and r.started_at is not null) as worked
               from issue_links l join issues i on i.id = l.issue_id
              where l.linked_id = ? and l.kind = 'part_of'
              order by {ORDER}"
        )))
        .bind(parent)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// Every task that has a sub-task.
    pub async fn parents(&self) -> Result<Vec<Uuid>> {
        Ok(sqlx::query_scalar(
            "select distinct linked_id from issue_links where kind = 'part_of' order by linked_id",
        )
        .fetch_all(&self.db.pool)
        .await?)
    }
}

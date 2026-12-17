//! What the links hold back: a task that waits for one it comes `after`, and
//! a sub-task that waits for a sibling that may work in its repository. The rules are the
//! engine's (`waits.rs`); these are the reads they need.

use super::sub_tasks::ORDER;
use super::{IssueLinkService, REACH};
use anyhow::Result;
use sqlx::AssertSqlSafe;
use uuid::Uuid;

/// Merged, done or cancelled: a task that no longer holds anything back. A
/// task closed without a repository never merges, so its status counts too.
const FINISHED: &str = "(i.merged_at is not null or i.status in ('done', 'cancelled'))";

/// Whether the sibling `i` has a run, of any kind.
const I_RAN: &str = "exists (select 1 from runs r where r.issue_id = i.id)";

/// Whether the task `t` that may be held has a run, of any kind.
const T_RAN: &str = "exists (select 1 from runs r where r.issue_id = t.id)";

/// Whether the family of the parent `p` is underway: the parent has not
/// finished and one of its sub-tasks was worked on (a claimed run, or merged
/// or Done). A queued run alone does not count, as every queued sub-task has
/// one. The queue's ranking and the parent's shown status both read this.
pub(crate) const FAMILY_UNDERWAY: &str = "(p.merged_at is null and p.status not in ('done', 'cancelled')
  and exists (select 1 from issue_links fl join issues c on c.id = fl.issue_id
               where fl.linked_id = p.id and fl.kind = 'part_of'
                 and (c.merged_at is not null or c.status = 'done'
                      or exists (select 1 from runs fr where fr.issue_id = c.id and fr.started_at is not null))))";

impl IssueLinkService<'_> {
    /// The key of one unfinished task this one comes after, in any number of
    /// steps; `None` when every one has finished.
    pub async fn held_by_after(&self, issue_id: Uuid) -> Result<Option<String>> {
        Ok(sqlx::query_scalar(AssertSqlSafe(format!(
            "{REACH} select i.issue_key from issues i join reach r on r.id = i.id
              where i.id <> ?1 and not {FINISHED} order by i.created_at, i.id limit 1"
        )))
        .bind(issue_id)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// The key of one unfinished sibling that holds this sub-task. Two
    /// siblings match unless both chose a repository and chose different
    /// ones: one with none may still choose the other's. An earlier sibling
    /// holds once it is out of Backlog or has a run, unless this one has a
    /// run and it has none; a later one holds only when it has a run and this
    /// one has none. The two cases exclude each other, so siblings never wait
    /// for each other.
    pub async fn held_by_sibling(&self, issue_id: Uuid) -> Result<Option<String>> {
        Ok(sqlx::query_scalar(AssertSqlSafe(format!(
            "select i.issue_key from issue_links me
               join issue_links s on s.linked_id = me.linked_id and s.kind = 'part_of' and s.issue_id <> me.issue_id
               join issues i on i.id = s.issue_id
               join issues t on t.id = me.issue_id
              where me.issue_id = ?1 and me.kind = 'part_of'
                and (i.repo_id is null or t.repo_id is null or i.repo_id = t.repo_id)
                and not {FINISHED}
                and case when (s.position, s.created_at, s.issue_id) < (me.position, me.created_at, me.issue_id)
                         then (i.status <> 'backlog' or {I_RAN}) and not ({T_RAN} and not {I_RAN})
                         else {I_RAN} and not {T_RAN} end
              order by s.position, s.created_at, s.issue_id limit 1"
        )))
        .bind(issue_id)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// Whether a person started the task, which lets it past every hold for
    /// good.
    pub async fn let_through(&self, issue_id: Uuid) -> Result<bool> {
        Ok(
            sqlx::query_scalar("select let_through_at is not null from issues where id = ?")
                .bind(issue_id)
                .fetch_one(&self.db.pool)
                .await?,
        )
    }

    /// Whether any run was ever started on the task.
    pub async fn has_started(&self, issue_id: Uuid) -> Result<bool> {
        Ok(
            sqlx::query_scalar("select exists(select 1 from runs where issue_id = ?)")
                .bind(issue_id)
                .fetch_one(&self.db.pool)
                .await?,
        )
    }

    /// Whether the family of `parent` is underway, as `FAMILY_UNDERWAY` says.
    pub async fn family_underway(&self, parent: Uuid) -> Result<bool> {
        Ok(sqlx::query_scalar(AssertSqlSafe(format!(
            "select exists(select 1 from issues p where p.id = ? and {FAMILY_UNDERWAY})"
        )))
        .bind(parent)
        .fetch_one(&self.db.pool)
        .await?)
    }

    /// The tasks a finished task may have held: those with a direct `after`
    /// link to it, then its siblings in order. Finished and blocked tasks are
    /// left out, as nothing starts on them.
    pub async fn released_by(&self, issue_id: Uuid) -> Result<Vec<Uuid>> {
        let mut released: Vec<Uuid> = sqlx::query_scalar(AssertSqlSafe(format!(
            "select i.id from issue_links l join issues i on i.id = l.issue_id
              where l.linked_id = ? and l.kind = 'after'
                and not {FINISHED} and i.status <> 'blocked'
              order by l.created_at, i.id"
        )))
        .bind(issue_id)
        .fetch_all(&self.db.pool)
        .await?;
        let siblings: Vec<Uuid> = sqlx::query_scalar(AssertSqlSafe(format!(
            "select i.id from issue_links me
               join issue_links l on l.linked_id = me.linked_id and l.kind = 'part_of' and l.issue_id <> me.issue_id
               join issues i on i.id = l.issue_id
              where me.issue_id = ? and me.kind = 'part_of'
                and not {FINISHED} and i.status <> 'blocked'
              order by {ORDER}"
        )))
        .bind(issue_id)
        .fetch_all(&self.db.pool)
        .await?;
        for sibling in siblings {
            if !released.contains(&sibling) {
                released.push(sibling);
            }
        }
        Ok(released)
    }

    /// A parent's sub-tasks that have not finished, in order.
    pub async fn unfinished_sub_tasks(&self, parent: Uuid) -> Result<Vec<Uuid>> {
        Ok(sqlx::query_scalar(AssertSqlSafe(format!(
            "select i.id from issue_links l join issues i on i.id = l.issue_id
              where l.linked_id = ? and l.kind = 'part_of' and not {FINISHED}
              order by {ORDER}"
        )))
        .bind(parent)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// A parent's sub-tasks that have not finished and never started, in
    /// order.
    pub async fn unstarted_sub_tasks(&self, parent: Uuid) -> Result<Vec<Uuid>> {
        Ok(sqlx::query_scalar(AssertSqlSafe(format!(
            "select i.id from issue_links l join issues i on i.id = l.issue_id
              where l.linked_id = ? and l.kind = 'part_of' and not {FINISHED}
                and not exists (select 1 from runs r where r.issue_id = i.id)
              order by {ORDER}"
        )))
        .bind(parent)
        .fetch_all(&self.db.pool)
        .await?)
    }
}

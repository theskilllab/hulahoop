//! What screens and the person tools read about tasks beyond the task
//! itself: its history, its approval, and what changed in a workspace.

use super::IssueService;
use crate::model::{Approval, IssueEventEntry};
use anyhow::Result;
use uuid::Uuid;

/// A status move: the task's key, id and title, the statuses it moved from
/// and to, the name of whoever moved it, and when, as stored.
pub type Moved = (
    String,
    Uuid,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    String,
);

/// A blocked task: its key, id and title, the comment pinned to it, and when
/// it was last blocked, as stored.
pub type Waiting = (String, Uuid, String, Option<String>, Option<String>);

/// A task in review with a pull request: its key, id and title, the pull
/// request's number and address, and when it last entered review, as stored.
pub type Ready = (String, Uuid, String, i64, Option<String>, Option<String>);

/// The statuses a task is open in, as Lumi's snapshot counts them.
pub const OPEN_STATUSES: [&str; 5] = ["backlog", "todo", "in_progress", "in_review", "blocked"];

impl IssueService<'_> {
    /// How many tasks of a workspace are in each open status, per project
    /// (`None` for tasks with no project): (project, status, count).
    pub async fn open_counts(
        &self,
        workspace_id: Uuid,
    ) -> Result<Vec<(Option<Uuid>, String, i64)>> {
        Ok(sqlx::query_as(
            "select project_id, status, count(*) from issues
              where workspace_id = ? and status in (?, ?, ?, ?, ?)
              group by project_id, status order by project_id, status",
        )
        .bind(workspace_id)
        .bind(OPEN_STATUSES[0])
        .bind(OPEN_STATUSES[1])
        .bind(OPEN_STATUSES[2])
        .bind(OPEN_STATUSES[3])
        .bind(OPEN_STATUSES[4])
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// The tasks a name refers to for a person: the task with that id, or
    /// with that key in any case, in a workspace the person is a member of.
    /// A key can match once per workspace.
    pub async fn named_for(&self, user_id: Uuid, named: &str) -> Result<Vec<Uuid>> {
        Ok(sqlx::query_scalar(
            "select i.id from issues i
              where (i.id = ? or upper(i.issue_key) = upper(?))
                and i.workspace_id in (select workspace_id from workspace_members where user_id = ?)",
        )
        .bind(Uuid::try_parse(named).ok())
        .bind(named)
        .bind(user_id)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// A task's status moves, oldest first, with the name of whoever made
    /// each.
    pub async fn history(&self, id: Uuid) -> Result<Vec<IssueEventEntry>> {
        Ok(sqlx::query_as::<_, IssueEventEntry>(
            "select e.kind, e.from_status, e.to_status, u.name as actor, e.created_at \
             from issue_events e left join users u on u.id = e.actor_id \
             where e.issue_id = ? order by e.created_at, e.id",
        )
        .bind(id)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// A task's newest approval that still stands.
    pub async fn approval(&self, id: Uuid) -> Result<Option<Approval>> {
        Ok(sqlx::query_as::<_, Approval>(
            "select * from approvals where issue_id = ? and voided_at is null order by created_at desc limit 1",
        )
        .bind(id)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// The first `limit` status moves in a workspace after `since`, oldest
    /// first.
    pub async fn moved_since(
        &self,
        workspace_id: Uuid,
        since: &str,
        limit: i64,
    ) -> Result<Vec<Moved>> {
        Ok(sqlx::query_as(
            "select i.issue_key, i.id, i.title, e.from_status, e.to_status, u.name, e.created_at
               from issue_events e join issues i on i.id = e.issue_id
               left join users u on u.id = e.actor_id
              where i.workspace_id = ? and e.kind = 'status'
                and julianday(e.created_at) > julianday(?)
              order by julianday(e.created_at), e.rowid limit ?",
        )
        .bind(workspace_id)
        .bind(since)
        .bind(limit)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// A workspace's blocked tasks, longest untouched first.
    pub async fn waiting_on_a_person(
        &self,
        workspace_id: Uuid,
        limit: i64,
    ) -> Result<Vec<Waiting>> {
        Ok(sqlx::query_as(
            "select i.issue_key, i.id, i.title, c.body,
                    (select max(e.created_at) from issue_events e
                      where e.issue_id = i.id and e.kind = 'status' and e.to_status = 'blocked')
               from issues i left join comments c on c.id = i.pinned_comment_id
              where i.workspace_id = ? and i.status = 'blocked'
              order by i.updated_at limit ?",
        )
        .bind(workspace_id)
        .bind(limit)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// A workspace's tasks in review that have a pull request and no live
    /// run, longest untouched first.
    pub async fn ready_for_review(&self, workspace_id: Uuid, limit: i64) -> Result<Vec<Ready>> {
        Ok(sqlx::query_as(
            "select i.issue_key, i.id, i.title, i.pr_number, i.pr_url,
                    (select max(e.created_at) from issue_events e
                      where e.issue_id = i.id and e.kind = 'status' and e.to_status = 'in_review')
               from issues i
              where i.workspace_id = ? and i.status = 'in_review' and i.pr_number is not null
                and not exists (select 1 from runs r where r.issue_id = i.id
                                 and r.status in ('queued', 'running'))
              order by i.updated_at limit ?",
        )
        .bind(workspace_id)
        .bind(limit)
        .fetch_all(&self.db.pool)
        .await?)
    }
}

//! What a person does to a task: filing it, editing it, moving it between
//! projects and repositories, recording its merge. Also the keys tasks are
//! named by, and the lists and lookups.

use super::IssueService;
use crate::db::now_rfc3339;
use crate::model::Issue;
use anyhow::Result;
use hulahoop_core::IssueStatus;
use sqlx::{AssertSqlSafe, QueryBuilder, SqliteConnection};
use uuid::Uuid;

/// The statuses in which a task's work is over either way.
const FINISHED: [IssueStatus; 2] = [IssueStatus::Done, IssueStatus::Cancelled];

/// A task to file. Its number, key and repository are already settled.
pub struct IssueRecord<'a> {
    pub workspace_id: Uuid,
    pub project_id: Option<Uuid>,
    pub repo_id: Option<Uuid>,
    pub milestone_id: Option<Uuid>,
    pub number: i64,
    pub issue_key: &'a str,
    pub title: &'a str,
    pub body: &'a str,
    pub priority: &'a str,
    pub due_date: Option<String>,
}

/// A piece of a task's text a person can change.
#[derive(Clone, Copy)]
pub enum TextField {
    Title,
    Body,
    Priority,
}

impl TextField {
    fn column(self) -> &'static str {
        match self {
            TextField::Title => "title",
            TextField::Body => "body",
            TextField::Priority => "priority",
        }
    }
}

impl IssueService<'_> {
    /// File a task in the backlog and return its id.
    pub async fn create(&self, new: IssueRecord<'_>) -> Result<Uuid> {
        let id = Uuid::now_v7();
        let now = now_rfc3339();
        sqlx::query(
            "insert into issues (id, workspace_id, project_id, repo_id, milestone_id, number, issue_key, title, body, status, priority, due_date, created_at, updated_at)
             values (?, ?, ?, ?, ?, ?, ?, ?, ?, 'backlog', ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(new.workspace_id)
        .bind(new.project_id)
        .bind(new.repo_id)
        .bind(new.milestone_id)
        .bind(new.number)
        .bind(new.issue_key)
        .bind(new.title)
        .bind(new.body)
        .bind(new.priority)
        .bind(new.due_date)
        .bind(&now)
        .bind(&now)
        .execute(&self.db.pool)
        .await?;
        Ok(id)
    }

    /// A workspace's tasks, newest first, optionally within one project and
    /// one status. Finished tasks are left out unless asked for: a board that
    /// keeps every finished task for ever buries the work in flight. With
    /// `top_level`, sub-tasks are left out too. With `ready`, only tasks in
    /// Backlog carrying that marker: the marker means nothing elsewhere.
    pub async fn list(
        &self,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
        status: Option<&str>,
        include_done: bool,
        top_level: bool,
        ready: Option<bool>,
    ) -> Result<Vec<Issue>> {
        Ok(sqlx::query_as::<_, Issue>(
            "select * from issues
              where workspace_id = ?
                and (? is null or project_id = ?)
                and (? is null or status = ?)
                and (? or status not in (?, ?))
                and (not ? or id not in (select issue_id from issue_links where kind = 'part_of'))
                and (? is null or (status = 'backlog' and ready = ?))
              order by created_at desc",
        )
        .bind(workspace_id)
        .bind(project_id)
        .bind(project_id)
        .bind(status)
        .bind(status)
        .bind(include_done)
        .bind(FINISHED[0].as_str())
        .bind(FINISHED[1].as_str())
        .bind(top_level)
        .bind(ready)
        .bind(ready)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// How many finished tasks a workspace has. With no projects named and
    /// `no_project` off, all of them; otherwise those in one of `project_ids`
    /// or, with `no_project`, in none.
    pub async fn finished_count(
        &self,
        workspace_id: Uuid,
        project_ids: &[Uuid],
        no_project: bool,
    ) -> Result<i64> {
        let mut query = QueryBuilder::new("select count(*) from issues where workspace_id = ");
        query.push_bind(workspace_id);
        query.push(" and status in (");
        query.push_bind(FINISHED[0].as_str());
        query.push(", ");
        query.push_bind(FINISHED[1].as_str());
        query.push(")");
        if !project_ids.is_empty() || no_project {
            query.push(" and (");
            if no_project {
                query.push("project_id is null");
            }
            if !project_ids.is_empty() {
                if no_project {
                    query.push(" or ");
                }
                query.push("project_id in (");
                let mut ids = query.separated(", ");
                for id in project_ids {
                    ids.push_bind(*id);
                }
                query.push(")");
            }
            query.push(")");
        }
        Ok(query.build_query_scalar().fetch_one(&self.db.pool).await?)
    }

    /// The newest `limit` tasks of a workspace.
    pub async fn recent(&self, workspace_id: Uuid, limit: i64) -> Result<Vec<Issue>> {
        Ok(sqlx::query_as::<_, Issue>(
            "select * from issues where workspace_id = ? order by created_at desc limit ?",
        )
        .bind(workspace_id)
        .bind(limit)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// The task a key such as `HUL-39` names in a workspace.
    pub async fn find_by_key(&self, workspace_id: Uuid, key: &str) -> Result<Option<Issue>> {
        Ok(sqlx::query_as::<_, Issue>(
            "select * from issues where workspace_id = ? and issue_key = ?",
        )
        .bind(workspace_id)
        .bind(key)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// The task whose work a pull request carries: the newest one, when a
    /// number was reused.
    pub async fn find_by_pull_request(&self, repo_id: Uuid, number: i64) -> Result<Option<Issue>> {
        Ok(sqlx::query_as::<_, Issue>(
            "select * from issues where repo_id = ? and pr_number = ? order by created_at desc limit 1",
        )
        .bind(repo_id)
        .bind(number)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// Change a task's title, body or priority.
    pub async fn set_text(&self, id: Uuid, field: TextField, value: &str) -> Result<()> {
        // The column name comes from the enum above, never from a caller.
        sqlx::query(AssertSqlSafe(format!(
            "update issues set {} = ?, updated_at = ? where id = ?",
            field.column()
        )))
        .bind(value)
        .bind(now_rfc3339())
        .bind(id)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Mark a task Ready, or with `false`, Unplanned.
    pub async fn set_ready(&self, id: Uuid, ready: bool) -> Result<()> {
        sqlx::query("update issues set ready = ?, updated_at = ? where id = ?")
            .bind(ready)
            .bind(now_rfc3339())
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Whether any task of a workspace, in any status, is marked Ready.
    pub async fn any_ready(&self, workspace_id: Uuid) -> Result<bool> {
        Ok(sqlx::query_scalar(
            "select exists(select 1 from issues where workspace_id = ? and ready = 1)",
        )
        .bind(workspace_id)
        .fetch_one(&self.db.pool)
        .await?)
    }

    /// Say who is on a task, or with `None` for both, that nobody is.
    pub async fn set_assignee(
        &self,
        id: Uuid,
        assignee_type: Option<&str>,
        assignee_id: Option<String>,
    ) -> Result<()> {
        sqlx::query(
            "update issues set assignee_type = ?, assignee_id = ?, updated_at = ? where id = ?",
        )
        .bind(assignee_type)
        .bind(assignee_id)
        .bind(now_rfc3339())
        .bind(id)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Set a task's due date, or clear it with `None`.
    pub async fn set_due_date(&self, id: Uuid, due_date: Option<String>) -> Result<()> {
        sqlx::query("update issues set due_date = ?, updated_at = ? where id = ?")
            .bind(due_date)
            .bind(now_rfc3339())
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Put a task under a milestone, or with `None` under no milestone.
    pub async fn set_milestone(&self, id: Uuid, milestone_id: Option<Uuid>) -> Result<()> {
        sqlx::query("update issues set milestone_id = ?, updated_at = ? where id = ?")
            .bind(milestone_id)
            .bind(now_rfc3339())
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Record why a task was abandoned.
    pub async fn set_abandon_reason(&self, id: Uuid, reason: &str) -> Result<()> {
        sqlx::query("update issues set abandon_reason = ? where id = ?")
            .bind(reason)
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Move a task to another project and repository, or out of every
    /// project. Its key stays as it is.
    pub async fn move_to(
        &self,
        id: Uuid,
        project_id: Option<Uuid>,
        repo_id: Option<Uuid>,
    ) -> Result<()> {
        sqlx::query("update issues set project_id = ?, repo_id = ?, updated_at = ? where id = ?")
            .bind(project_id)
            .bind(repo_id)
            .bind(now_rfc3339())
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Set or clear the repository a task works in at the time `at`, inside
    /// the transaction that records who chose it.
    pub async fn set_repo_in(
        connection: &mut SqliteConnection,
        id: Uuid,
        repo_id: Option<Uuid>,
        at: &str,
    ) -> Result<()> {
        sqlx::query("update issues set repo_id = ?, updated_at = ? where id = ?")
            .bind(repo_id)
            .bind(at)
            .bind(id)
            .execute(connection)
            .await?;
        Ok(())
    }

    /// Take every task out of a repository, inside the transaction that
    /// unlinks it.
    pub async fn leave_repo_in(connection: &mut SqliteConnection, repo_id: Uuid) -> Result<()> {
        sqlx::query("update issues set repo_id = null where repo_id = ?")
            .bind(repo_id)
            .execute(connection)
            .await?;
        Ok(())
    }

    /// How many tasks in a repository are not finished.
    pub async fn unfinished_in_repo(&self, repo_id: Uuid) -> Result<i64> {
        Ok(sqlx::query_scalar(
            "select count(*) from issues where repo_id = ? and status not in ('done', 'cancelled')",
        )
        .bind(repo_id)
        .fetch_one(&self.db.pool)
        .await?)
    }

    /// The highest task number in a project, or among a workspace's tasks
    /// that belong to no project. `None` when there are none yet.
    pub async fn highest_number(
        &self,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
    ) -> Result<Option<i64>> {
        let highest: Option<(Option<i64>,)> =
            match project_id {
                Some(id) => {
                    sqlx::query_as("select max(number) from issues where project_id = ?")
                        .bind(id)
                        .fetch_optional(&self.db.pool)
                        .await?
                }
                None => sqlx::query_as(
                    "select max(number) from issues where workspace_id = ? and project_id is null",
                )
                .bind(workspace_id)
                .fetch_optional(&self.db.pool)
                .await?,
            };
        Ok(highest.and_then(|(number,)| number))
    }

    /// Whether any task already has this key.
    pub async fn key_taken(&self, key: &str) -> Result<bool> {
        Ok(
            sqlx::query_scalar("select exists(select 1 from issues where issue_key = ?)")
                .bind(key)
                .fetch_one(&self.db.pool)
                .await?,
        )
    }

    /// Rewrite the keys of a project's tasks to a new prefix. Keys are
    /// stored, so renaming a prefix is a decision about the past too.
    pub async fn rekey_project(&self, project_id: Uuid, prefix: &str) -> Result<()> {
        sqlx::query("update issues set issue_key = ? || '-' || number where project_id = ?")
            .bind(prefix)
            .bind(project_id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Rewrite the keys of a workspace's tasks that belong to no project.
    pub async fn rekey_workspace(&self, workspace_id: Uuid, prefix: &str) -> Result<()> {
        sqlx::query(
            "update issues set issue_key = ? || '-' || number where workspace_id = ? and project_id is null",
        )
        .bind(prefix)
        .bind(workspace_id)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Record that a task's work merged at `merged_at`, with the revision it
    /// merged as when one is known.
    pub async fn set_merged(
        &self,
        id: Uuid,
        merge_revision: Option<&str>,
        merged_at: &str,
    ) -> Result<()> {
        match merge_revision {
            Some(revision) => {
                sqlx::query(
                    "update issues set merge_revision = ?, merged_at = ?, updated_at = ? where id = ?",
                )
                .bind(revision)
                .bind(merged_at)
                .bind(now_rfc3339())
                .bind(id)
                .execute(&self.db.pool)
                .await?;
            }
            None => {
                sqlx::query("update issues set merged_at = ?, updated_at = ? where id = ?")
                    .bind(merged_at)
                    .bind(now_rfc3339())
                    .bind(id)
                    .execute(&self.db.pool)
                    .await?;
            }
        }
        Ok(())
    }

    /// Forget that a task merged: a parent that leaves Done because one of
    /// its sub-tasks is open again.
    pub async fn clear_merged(&self, id: Uuid) -> Result<()> {
        sqlx::query(
            "update issues set merged_at = null, merge_revision = null, updated_at = ? where id = ?",
        )
        .bind(now_rfc3339())
        .bind(id)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// The tasks that have sat untouched since `settled` with no run live and
    /// none finished since then, longest untouched first. Blocked, done and
    /// cancelled tasks are left out: they can never take a turn.
    pub async fn idle_since(&self, settled: &str) -> Result<Vec<Uuid>> {
        Ok(sqlx::query_scalar(
            "select i.id from issues i
              where i.status not in ('blocked', 'done', 'cancelled')
                and i.updated_at < ?
                and not exists (select 1 from runs r where r.issue_id = i.id and r.status in ('queued', 'running'))
                and not exists (select 1 from runs r where r.issue_id = i.id and coalesce(r.finished_at, r.created_at) >= ?)
              order by i.updated_at",
        )
        .bind(settled)
        .bind(settled)
        .fetch_all(&self.db.pool)
        .await?)
    }
}

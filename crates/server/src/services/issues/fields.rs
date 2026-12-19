//! What a person does to a task: filing it, editing it, moving it between
//! projects and repositories, recording its merge. Also the keys tasks are
//! named by, and the lists and lookups.

use super::rows::live_run;
use super::IssueService;
use crate::db::now_rfc3339;
use crate::model::Issue;
use crate::services::stored::row_limit;
use anyhow::Result;
use hulahoop_core::IssueStatus;
use hulahoop_entity::issues::{ActiveModel, Column};
use hulahoop_entity::prelude::{IssueLinks, Issues, Runs};
use hulahoop_entity::{issue_links, runs};
use sea_orm::sea_query::{Expr, ExprTrait, Func, Query};
use sea_orm::ActiveValue::Set;
use sea_orm::{
    ColumnTrait, Condition, ConnectionTrait, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder,
    QuerySelect, QueryTrait, UpdateMany,
};
use uuid::Uuid;

/// The statuses in which a task's work is over either way.
const FINISHED: [IssueStatus; 2] = [IssueStatus::Done, IssueStatus::Cancelled];

/// The names of the `FINISHED` statuses, as stored.
pub(super) fn finished() -> [&'static str; 2] {
    FINISHED.map(|status| status.as_str())
}

/// An update of one task that leaves `updated_at` as it is.
pub(super) fn update(id: Uuid) -> UpdateMany<Issues> {
    Issues::update_many().filter(Column::Id.eq(id))
}

/// An update of one task that marks it changed now.
pub(super) fn touch(id: Uuid) -> UpdateMany<Issues> {
    update(id).col_expr(Column::UpdatedAt, Expr::val(now_rfc3339()))
}

/// A key made of `prefix` and the task's own number, as `HUL-39`. The query
/// builder has no name for SQLite's `||`.
fn key_with(prefix: &str) -> Expr {
    Expr::cust_with_exprs(
        "? || '-' || ?",
        [Expr::val(prefix), Expr::col(Column::Number)],
    )
}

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
    fn column(self) -> Column {
        match self {
            TextField::Title => Column::Title,
            TextField::Body => Column::Body,
            TextField::Priority => Column::Priority,
        }
    }
}

impl IssueService<'_> {
    /// File a task in the backlog and return its id. Columns not named keep
    /// the schema's defaults.
    pub async fn create(&self, new: IssueRecord<'_>) -> Result<Uuid> {
        let id = Uuid::now_v7();
        let now = now_rfc3339();
        let row = ActiveModel {
            id: Set(id),
            workspace_id: Set(new.workspace_id),
            project_id: Set(new.project_id),
            repo_id: Set(new.repo_id),
            milestone_id: Set(new.milestone_id),
            number: Set(new.number),
            issue_key: Set(new.issue_key.to_owned()),
            title: Set(new.title.to_owned()),
            body: Set(new.body.to_owned()),
            status: Set("backlog".to_owned()),
            priority: Set(new.priority.to_owned()),
            due_date: Set(new.due_date),
            created_at: Set(now.clone()),
            updated_at: Set(now),
            ..Default::default()
        };
        Issues::insert(row)
            .exec_without_returning(&self.db.orm)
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
        let sub_tasks = Query::select()
            .column(issue_links::Column::IssueId)
            .from(IssueLinks)
            .and_where(Expr::col(issue_links::Column::Kind).eq("part_of"))
            .to_owned();
        let rows = Issues::find()
            .filter(Column::WorkspaceId.eq(workspace_id))
            .apply_if(project_id, |query, id| {
                query.filter(Column::ProjectId.eq(id))
            })
            .apply_if(status, |query, status| {
                query.filter(Column::Status.eq(status))
            })
            .apply_if((!include_done).then_some(()), |query, ()| {
                query.filter(Column::Status.is_not_in(finished()))
            })
            .apply_if(top_level.then_some(sub_tasks), |query, sub_tasks| {
                query.filter(Column::Id.not_in_subquery(sub_tasks))
            })
            .apply_if(ready, |query, ready| {
                query.filter(
                    Column::Status
                        .eq("backlog")
                        .and(Column::Ready.eq(i64::from(ready))),
                )
            })
            .order_by_desc(Column::CreatedAt)
            .all(&self.db.orm)
            .await?;
        rows.into_iter().map(Issue::try_from).collect()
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
        let mut query = Issues::find()
            .filter(Column::WorkspaceId.eq(workspace_id))
            .filter(Column::Status.is_in(finished()));
        if !project_ids.is_empty() || no_project {
            let mut within = Condition::any();
            if no_project {
                within = within.add(Column::ProjectId.is_null());
            }
            if !project_ids.is_empty() {
                within = within.add(Column::ProjectId.is_in(project_ids.iter().copied()));
            }
            query = query.filter(within);
        }
        Ok(i64::try_from(query.count(&self.db.orm).await?)?)
    }

    /// The newest `limit` tasks of a workspace.
    pub async fn recent(&self, workspace_id: Uuid, limit: i64) -> Result<Vec<Issue>> {
        let rows = Issues::find()
            .filter(Column::WorkspaceId.eq(workspace_id))
            .order_by_desc(Column::CreatedAt)
            .limit(row_limit(limit))
            .all(&self.db.orm)
            .await?;
        rows.into_iter().map(Issue::try_from).collect()
    }

    /// The task a key such as `HUL-39` names in a workspace.
    pub async fn find_by_key(&self, workspace_id: Uuid, key: &str) -> Result<Option<Issue>> {
        Issues::find()
            .filter(Column::WorkspaceId.eq(workspace_id))
            .filter(Column::IssueKey.eq(key))
            .one(&self.db.orm)
            .await?
            .map(Issue::try_from)
            .transpose()
    }

    /// The task whose work a pull request carries: the newest one, when a
    /// number was reused.
    pub async fn find_by_pull_request(&self, repo_id: Uuid, number: i64) -> Result<Option<Issue>> {
        Issues::find()
            .filter(Column::RepoId.eq(repo_id))
            .filter(Column::PrNumber.eq(number))
            .order_by_desc(Column::CreatedAt)
            .one(&self.db.orm)
            .await?
            .map(Issue::try_from)
            .transpose()
    }

    /// Change a task's title, body or priority.
    pub async fn set_text(&self, id: Uuid, field: TextField, value: &str) -> Result<()> {
        touch(id)
            .col_expr(field.column(), Expr::val(value))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Mark a task Ready, or with `false`, Unplanned.
    pub async fn set_ready(&self, id: Uuid, ready: bool) -> Result<()> {
        touch(id)
            .col_expr(Column::Ready, Expr::val(i64::from(ready)))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Whether any task of a workspace, in any status, is marked Ready.
    pub async fn any_ready(&self, workspace_id: Uuid) -> Result<bool> {
        let row: Option<Uuid> = Issues::find()
            .select_only()
            .column(Column::Id)
            .filter(Column::WorkspaceId.eq(workspace_id))
            .filter(Column::Ready.eq(1))
            .limit(1)
            .into_tuple()
            .one(&self.db.orm)
            .await?;
        Ok(row.is_some())
    }

    /// Say who is on a task, or with `None` for both, that nobody is.
    pub async fn set_assignee(
        &self,
        id: Uuid,
        assignee_type: Option<&str>,
        assignee_id: Option<String>,
    ) -> Result<()> {
        touch(id)
            .col_expr(Column::AssigneeType, Expr::val(assignee_type))
            .col_expr(Column::AssigneeId, Expr::val(assignee_id))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Set a task's due date, or clear it with `None`.
    pub async fn set_due_date(&self, id: Uuid, due_date: Option<String>) -> Result<()> {
        touch(id)
            .col_expr(Column::DueDate, Expr::val(due_date))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Put a task under a milestone, or with `None` under no milestone.
    pub async fn set_milestone(&self, id: Uuid, milestone_id: Option<Uuid>) -> Result<()> {
        touch(id)
            .col_expr(Column::MilestoneId, Expr::val(milestone_id))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Record why a task was abandoned. The task does not count as changed.
    pub async fn set_abandon_reason(&self, id: Uuid, reason: &str) -> Result<()> {
        update(id)
            .col_expr(Column::AbandonReason, Expr::val(reason))
            .exec(&self.db.orm)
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
        touch(id)
            .col_expr(Column::ProjectId, Expr::val(project_id))
            .col_expr(Column::RepoId, Expr::val(repo_id))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Set or clear the repository a task works in at the time `at`, inside
    /// the transaction that records who chose it.
    pub async fn set_repo_in<C: ConnectionTrait>(
        connection: &C,
        id: Uuid,
        repo_id: Option<Uuid>,
        at: &str,
    ) -> Result<()> {
        update(id)
            .col_expr(Column::RepoId, Expr::val(repo_id))
            .col_expr(Column::UpdatedAt, Expr::val(at))
            .exec(connection)
            .await?;
        Ok(())
    }

    /// Take every task out of a repository, inside the transaction that
    /// unlinks it. The tasks do not count as changed.
    pub async fn leave_repo_in<C: ConnectionTrait>(connection: &C, repo_id: Uuid) -> Result<()> {
        Issues::update_many()
            .col_expr(Column::RepoId, Expr::val(None::<Uuid>))
            .filter(Column::RepoId.eq(repo_id))
            .exec(connection)
            .await?;
        Ok(())
    }

    /// How many tasks in a repository are not finished.
    pub async fn unfinished_in_repo(&self, repo_id: Uuid) -> Result<i64> {
        let count = Issues::find()
            .filter(Column::RepoId.eq(repo_id))
            .filter(Column::Status.is_not_in(["done", "cancelled"]))
            .count(&self.db.orm)
            .await?;
        Ok(i64::try_from(count)?)
    }

    /// The highest task number in a project, or among a workspace's tasks
    /// that belong to no project. `None` when there are none yet: the
    /// maximum over no rows is null.
    pub async fn highest_number(
        &self,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
    ) -> Result<Option<i64>> {
        let within = match project_id {
            Some(id) => Condition::all().add(Column::ProjectId.eq(id)),
            None => Condition::all()
                .add(Column::WorkspaceId.eq(workspace_id))
                .add(Column::ProjectId.is_null()),
        };
        let highest: Option<Option<i64>> = Issues::find()
            .select_only()
            .expr(Expr::col(Column::Number).max())
            .filter(within)
            .into_tuple()
            .one(&self.db.orm)
            .await?;
        Ok(highest.flatten())
    }

    /// Whether any task already has this key.
    pub async fn key_taken(&self, key: &str) -> Result<bool> {
        let row: Option<Uuid> = Issues::find()
            .select_only()
            .column(Column::Id)
            .filter(Column::IssueKey.eq(key))
            .limit(1)
            .into_tuple()
            .one(&self.db.orm)
            .await?;
        Ok(row.is_some())
    }

    /// Rewrite the keys of a project's tasks to a new prefix. Keys are
    /// stored, so renaming a prefix is a decision about the past too.
    pub async fn rekey_project(&self, project_id: Uuid, prefix: &str) -> Result<()> {
        Issues::update_many()
            .col_expr(Column::IssueKey, key_with(prefix))
            .filter(Column::ProjectId.eq(project_id))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Rewrite the keys of a workspace's tasks that belong to no project.
    pub async fn rekey_workspace(&self, workspace_id: Uuid, prefix: &str) -> Result<()> {
        Issues::update_many()
            .col_expr(Column::IssueKey, key_with(prefix))
            .filter(Column::WorkspaceId.eq(workspace_id))
            .filter(Column::ProjectId.is_null())
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Record that a task's work merged at `merged_at`, with the revision it
    /// merged as when one is known. Without one, a revision stored before
    /// stays.
    pub async fn set_merged(
        &self,
        id: Uuid,
        merge_revision: Option<&str>,
        merged_at: &str,
    ) -> Result<()> {
        let mut merged = touch(id).col_expr(Column::MergedAt, Expr::val(merged_at));
        if let Some(revision) = merge_revision {
            merged = merged.col_expr(Column::MergeRevision, Expr::val(revision));
        }
        merged.exec(&self.db.orm).await?;
        Ok(())
    }

    /// Forget that a task merged: a parent that leaves Done because one of
    /// its sub-tasks is open again.
    pub async fn clear_merged(&self, id: Uuid) -> Result<()> {
        touch(id)
            .col_expr(Column::MergedAt, Expr::val(None::<String>))
            .col_expr(Column::MergeRevision, Expr::val(None::<String>))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// The tasks that have sat untouched since `settled` with no run live and
    /// none finished since then, longest untouched first. Blocked, done and
    /// cancelled tasks are left out: they can never take a turn.
    pub async fn idle_since(&self, settled: &str) -> Result<Vec<Uuid>> {
        let recent_run = Query::select()
            .expr(Expr::val(1))
            .from(Runs)
            .and_where(Expr::col((Runs, runs::Column::IssueId)).equals((Issues, Column::Id)))
            .and_where(
                Expr::expr(Func::coalesce([
                    Expr::col((Runs, runs::Column::FinishedAt)),
                    Expr::col((Runs, runs::Column::CreatedAt)),
                ]))
                .gte(settled),
            )
            .to_owned();
        Ok(Issues::find()
            .select_only()
            .column(Column::Id)
            .filter(Column::Status.is_not_in(["blocked", "done", "cancelled"]))
            .filter(Column::UpdatedAt.lt(settled))
            .filter(Expr::exists(live_run()).not())
            .filter(Expr::exists(recent_run).not())
            .order_by_asc(Column::UpdatedAt)
            .into_tuple()
            .all(&self.db.orm)
            .await?)
    }
}

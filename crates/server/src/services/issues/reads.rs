//! What screens and the person tools read about tasks beyond the task
//! itself: its history, its approval, and what changed in a workspace.

use super::rows::live_run;
use super::IssueService;
use crate::model::{Approval, IssueEventEntry};
use crate::services::stored::row_limit;
use anyhow::Result;
use hulahoop_entity::prelude::{Approvals, Comments, IssueEvents, Issues, WorkspaceMembers};
use hulahoop_entity::{approvals, comments, issue_events, issues, users, workspace_members};
use sea_orm::sea_query::{Asterisk, Expr, ExprTrait, Func, Order, Query, SelectStatement};
use sea_orm::{
    ColumnTrait, Condition, EntityTrait, JoinType, QueryFilter, QueryOrder, QuerySelect,
    RelationTrait,
};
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

/// A status move as `history` reads it: kind, from, to, the actor's name and
/// when, as stored.
type EventRow = (
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    String,
);

/// The statuses a task is open in, as Lumi's snapshot counts them.
pub const OPEN_STATUSES: [&str; 5] = ["backlog", "todo", "in_progress", "in_review", "blocked"];

impl IssueService<'_> {
    /// How many tasks of a workspace are in each open status, per project
    /// (`None` for tasks with no project): (project, status, count).
    pub async fn open_counts(
        &self,
        workspace_id: Uuid,
    ) -> Result<Vec<(Option<Uuid>, String, i64)>> {
        Ok(Issues::find()
            .select_only()
            .column(issues::Column::ProjectId)
            .column(issues::Column::Status)
            .expr(Expr::col(Asterisk).count())
            .filter(issues::Column::WorkspaceId.eq(workspace_id))
            .filter(issues::Column::Status.is_in(OPEN_STATUSES))
            .group_by(issues::Column::ProjectId)
            .group_by(issues::Column::Status)
            .order_by_asc(issues::Column::ProjectId)
            .order_by_asc(issues::Column::Status)
            .into_tuple()
            .all(&self.db.orm)
            .await?)
    }

    /// The tasks a name refers to for a person: the task with that id, or
    /// with that key in any case, in a workspace the person is a member of.
    /// A key can match once per workspace. Case is folded by SQLite on both
    /// sides, as its `upper` folds ASCII only.
    pub async fn named_for(&self, user_id: Uuid, named: &str) -> Result<Vec<Uuid>> {
        let mut name = Condition::any().add(
            Func::upper(Expr::col((Issues, issues::Column::IssueKey)))
                .eq(Func::upper(Expr::val(named))),
        );
        if let Ok(id) = Uuid::try_parse(named) {
            name = name.add(issues::Column::Id.eq(id));
        }
        let memberships = Query::select()
            .column(workspace_members::Column::WorkspaceId)
            .from(WorkspaceMembers)
            .and_where(Expr::col(workspace_members::Column::UserId).eq(user_id))
            .to_owned();
        Ok(Issues::find()
            .select_only()
            .column(issues::Column::Id)
            .filter(name)
            .filter(issues::Column::WorkspaceId.in_subquery(memberships))
            .into_tuple()
            .all(&self.db.orm)
            .await?)
    }

    /// A task's status moves, oldest first, with the name of whoever made
    /// each.
    pub async fn history(&self, id: Uuid) -> Result<Vec<IssueEventEntry>> {
        let rows: Vec<EventRow> = IssueEvents::find()
            .select_only()
            .column(issue_events::Column::Kind)
            .column(issue_events::Column::FromStatus)
            .column(issue_events::Column::ToStatus)
            .column(users::Column::Name)
            .column(issue_events::Column::CreatedAt)
            .join(JoinType::LeftJoin, issue_events::Relation::Users.def())
            .filter(issue_events::Column::IssueId.eq(id))
            .order_by_asc(issue_events::Column::CreatedAt)
            .order_by_asc(issue_events::Column::Id)
            .into_tuple()
            .all(&self.db.orm)
            .await?;
        Ok(rows
            .into_iter()
            .map(
                |(kind, from_status, to_status, actor, created_at)| IssueEventEntry {
                    kind,
                    from_status,
                    to_status,
                    actor,
                    created_at,
                },
            )
            .collect())
    }

    /// A task's newest approval that still stands.
    pub async fn approval(&self, id: Uuid) -> Result<Option<Approval>> {
        Approvals::find()
            .filter(approvals::Column::IssueId.eq(id))
            .filter(approvals::Column::VoidedAt.is_null())
            .order_by_desc(approvals::Column::CreatedAt)
            .one(&self.db.orm)
            .await?
            .map(Approval::try_from)
            .transpose()
    }

    /// The first `limit` status moves in a workspace after `since`, oldest
    /// first; moves at the same time in the order they were written.
    pub async fn moved_since(
        &self,
        workspace_id: Uuid,
        since: &str,
        limit: i64,
    ) -> Result<Vec<Moved>> {
        let moved_at = || julianday(Expr::col((IssueEvents, issue_events::Column::CreatedAt)));
        Ok(IssueEvents::find()
            .select_only()
            .column(issues::Column::IssueKey)
            .column(issues::Column::Id)
            .column(issues::Column::Title)
            .column(issue_events::Column::FromStatus)
            .column(issue_events::Column::ToStatus)
            .column(users::Column::Name)
            .column(issue_events::Column::CreatedAt)
            .join(JoinType::InnerJoin, issue_events::Relation::Issues.def())
            .join(JoinType::LeftJoin, issue_events::Relation::Users.def())
            .filter(issues::Column::WorkspaceId.eq(workspace_id))
            .filter(issue_events::Column::Kind.eq("status"))
            .filter(moved_at().gt(julianday(Expr::val(since))))
            .order_by(moved_at(), Order::Asc)
            .order_by(event_rowid(), Order::Asc)
            .limit(row_limit(limit))
            .into_tuple()
            .all(&self.db.orm)
            .await?)
    }

    /// A workspace's blocked tasks, longest untouched first.
    pub async fn waiting_on_a_person(
        &self,
        workspace_id: Uuid,
        limit: i64,
    ) -> Result<Vec<Waiting>> {
        // The pinned comment has no foreign key, so the schema gives no
        // relation for it; the generated one is Lumi's question.
        let pinned = Issues::belongs_to(Comments)
            .from(issues::Column::PinnedCommentId)
            .to(comments::Column::Id);
        Ok(Issues::find()
            .select_only()
            .column(issues::Column::IssueKey)
            .column(issues::Column::Id)
            .column(issues::Column::Title)
            .column(comments::Column::Body)
            .expr(Expr::from(last_entered("blocked")))
            .join(JoinType::LeftJoin, pinned.into())
            .filter(issues::Column::WorkspaceId.eq(workspace_id))
            .filter(issues::Column::Status.eq("blocked"))
            .order_by_asc(issues::Column::UpdatedAt)
            .limit(row_limit(limit))
            .into_tuple()
            .all(&self.db.orm)
            .await?)
    }

    /// A workspace's tasks in review that have a pull request and no live
    /// run, longest untouched first.
    pub async fn ready_for_review(&self, workspace_id: Uuid, limit: i64) -> Result<Vec<Ready>> {
        Ok(Issues::find()
            .select_only()
            .column(issues::Column::IssueKey)
            .column(issues::Column::Id)
            .column(issues::Column::Title)
            .column(issues::Column::PrNumber)
            .column(issues::Column::PrUrl)
            .expr(Expr::from(last_entered("in_review")))
            .filter(issues::Column::WorkspaceId.eq(workspace_id))
            .filter(issues::Column::Status.eq("in_review"))
            .filter(issues::Column::PrNumber.is_not_null())
            .filter(Expr::exists(live_run()).not())
            .order_by_asc(issues::Column::UpdatedAt)
            .limit(row_limit(limit))
            .into_tuple()
            .all(&self.db.orm)
            .await?)
    }
}

/// When the task (`issues`) last moved into `status`, as stored: a scalar
/// sub-select, `None` when it never did.
fn last_entered(status: &str) -> SelectStatement {
    Query::select()
        .expr(Expr::col((IssueEvents, issue_events::Column::CreatedAt)).max())
        .from(IssueEvents)
        .and_where(
            Expr::col((IssueEvents, issue_events::Column::IssueId))
                .equals((Issues, issues::Column::Id)),
        )
        .and_where(Expr::col((IssueEvents, issue_events::Column::Kind)).eq("status"))
        .and_where(Expr::col((IssueEvents, issue_events::Column::ToStatus)).eq(status))
        .to_owned()
}

/// A stored time compared as SQLite's `julianday` reads it, so text written
/// in either time format orders by the moment it names.
fn julianday(time: Expr) -> Expr {
    Func::cust("julianday").arg(time).into()
}

/// An event's `rowid`, named with its table: the joined tables have one too.
fn event_rowid() -> Expr {
    Expr::cust("issue_events.rowid")
}

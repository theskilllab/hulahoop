//! Where the task of a run stands, as the scheduler ranks it: the task, its
//! milestone, its place among its parent's sub-tasks and the parent's own
//! standing.

use super::RunService;
use crate::services::issue_links::underway_of;
use anyhow::Result;
use hulahoop_entity::prelude::{IssueLinks, Issues, Milestones, Runs};
use hulahoop_entity::{issue_links, issues, milestones, runs};
use sea_orm::sea_query::{Alias, Expr, ExprTrait, Func};
use sea_orm::{
    Condition, EntityTrait, FromQueryResult, JoinType, QueryFilter, QuerySelect, RelationTrait,
    Select,
};
use uuid::Uuid;

/// Where the task of a queued run stands, as stored.
pub struct QueuedTask {
    pub run_id: Uuid,
    pub issue_key: String,
    pub status: String,
    pub priority: String,
    /// The target date of the task's milestone.
    pub target_date: Option<String>,
    /// The parent the task is a sub-task of.
    pub parent_id: Option<Uuid>,
    /// Its position among the parent's sub-tasks.
    pub position: Option<i64>,
    /// The parent's priority, for a sub-task.
    pub parent_priority: Option<String>,
    /// Whether the family the task is a sub-task of is underway.
    pub family_underway: bool,
    /// When the task's piece of work entered the line: the parent's place
    /// for a sub-task, the task's own otherwise (RFC 3339).
    pub line_entered_at: Option<String>,
    /// The target date of the parent's milestone, for a sub-task.
    pub parent_target_date: Option<String>,
}

/// A [`QueuedTask`] as the select reads it: the flag is a number.
#[derive(FromQueryResult)]
struct TaskRow {
    run_id: Uuid,
    issue_key: String,
    status: String,
    priority: String,
    target_date: Option<String>,
    parent_id: Option<Uuid>,
    position: Option<i64>,
    parent_priority: Option<String>,
    family_underway: i64,
    line_entered_at: Option<String>,
    parent_target_date: Option<String>,
}

impl From<TaskRow> for QueuedTask {
    fn from(row: TaskRow) -> Self {
        QueuedTask {
            run_id: row.run_id,
            issue_key: row.issue_key,
            status: row.status,
            priority: row.priority,
            target_date: row.target_date,
            parent_id: row.parent_id,
            position: row.position,
            parent_priority: row.parent_priority,
            family_underway: row.family_underway != 0,
            line_entered_at: row.line_entered_at,
            parent_target_date: row.parent_target_date,
        }
    }
}

impl RunService<'_> {
    /// The task of every queued run, with its milestone's date, its place
    /// among its parent's sub-tasks, the parent's priority and date, whether
    /// the family is underway and the piece's place in the line.
    pub async fn queued_tasks(&self) -> Result<Vec<QueuedTask>> {
        self.tasks_where(Expr::col((Runs, runs::Column::Status)).eq("queued"))
            .await
    }

    /// Where the task of each run that meets `condition` stands.
    pub(super) async fn tasks_where(&self, condition: Expr) -> Result<Vec<QueuedTask>> {
        let rows = tasks_of(condition)
            .into_model::<TaskRow>()
            .all(&self.db.orm)
            .await?;
        Ok(rows.into_iter().map(QueuedTask::from).collect())
    }
}

/// The select and joins that read where the task of a run stands, for the
/// runs that meet `condition` (on `runs`). The task's `part_of` link is `l`,
/// its parent `p` and the parent's milestone `pm`.
pub(super) fn tasks_of(condition: Expr) -> Select<Runs> {
    let (link, parent, parent_milestone) = (Alias::new("l"), Alias::new("p"), Alias::new("pm"));
    let task = |column: issues::Column| Expr::col((Issues, column));
    let of_parent = |column: issues::Column| Expr::col((parent.clone(), column));
    let line_entered_at = Expr::from(Func::coalesce([
        of_parent(issues::Column::LineEnteredAt),
        task(issues::Column::LineEnteredAt),
    ]));
    let family_underway = of_parent(issues::Column::Id)
        .is_not_null()
        .and(underway_of(parent.clone()));
    let mut select = Runs::find()
        .select_only()
        .column_as(Expr::col((Runs, runs::Column::Id)), "run_id")
        .column_as(task(issues::Column::IssueKey), "issue_key")
        .column_as(task(issues::Column::Status), "status")
        .column_as(task(issues::Column::Priority), "priority")
        .column_as(
            Expr::col((Milestones, milestones::Column::TargetDate)),
            "target_date",
        )
        .column_as(
            Expr::col((link.clone(), issue_links::Column::LinkedId)),
            "parent_id",
        )
        .column_as(
            Expr::col((link.clone(), issue_links::Column::Position)),
            "position",
        )
        .column_as(of_parent(issues::Column::Priority), "parent_priority")
        .column_as(family_underway, "family_underway")
        .column_as(line_entered_at, "line_entered_at")
        .column_as(
            Expr::col((parent_milestone.clone(), milestones::Column::TargetDate)),
            "parent_target_date",
        )
        .join(JoinType::InnerJoin, runs::Relation::Issues.def())
        .join(JoinType::LeftJoin, issues::Relation::Milestones.def())
        .filter(condition);
    let query = QuerySelect::query(&mut select);
    query.join_as(
        JoinType::LeftJoin,
        IssueLinks,
        link.clone(),
        Condition::all()
            .add(
                Expr::col((link.clone(), issue_links::Column::IssueId))
                    .equals((Issues, issues::Column::Id)),
            )
            .add(Expr::col((link.clone(), issue_links::Column::Kind)).eq("part_of")),
    );
    query.join_as(
        JoinType::LeftJoin,
        Issues,
        parent.clone(),
        Expr::col((parent.clone(), issues::Column::Id))
            .equals((link, issue_links::Column::LinkedId)),
    );
    query.join_as(
        JoinType::LeftJoin,
        Milestones,
        parent_milestone.clone(),
        Expr::col((parent_milestone, milestones::Column::Id))
            .equals((parent, issues::Column::MilestoneId)),
    );
    select
}

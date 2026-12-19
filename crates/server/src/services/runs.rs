//! Runs: one agent's turn on a task. This file reads them, `life.rs` holds
//! what the server writes on a run from queue to end, `spend.rs` what a run
//! used and how it is paid, `attempts.rs` the reads over a task's earlier
//! runs, `queue.rs` holds what the scheduler reads and writes, `turn.rs`
//! holds what a run says while it works, `reports.rs` holds the lists screens
//! read and `sums.rs` the sums over them, `rows.rs` turns stored rows into
//! runs, `archive.rs` moves an ended run's events out of the table,
//! `queued_tasks.rs` reads where a queued run's task stands, `measured.rs`
//! what finished runs measured, `active.rs` holds what an update reads before
//! it takes the queue, and `rooms.rs` what a run started light does to get
//! build room.

use crate::db::Db;
use crate::model::Run;
use anyhow::{anyhow, Result};
use hulahoop_entity::prelude::Runs;
use hulahoop_entity::{agents, runs};
use runs::Column;
use sea_orm::sea_query::{Expr, ExprTrait, Func};
use sea_orm::{
    ColumnTrait, EntityTrait, JoinType, PaginatorTrait, QueryFilter, QueryOrder, QuerySelect,
    RelationTrait, Select, UpdateMany,
};
use uuid::Uuid;

/// Reads and writes of runs. It holds the database; what it returns is plain
/// data.
pub struct RunService<'a> {
    db: &'a Db,
}

impl<'a> RunService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// One run, or `None` when there is no such run.
    pub async fn find(&self, id: Uuid) -> Result<Option<Run>> {
        Runs::find_by_id(id)
            .one(&self.db.orm)
            .await?
            .map(Run::try_from)
            .transpose()
    }

    /// One run. An error when there is no such run.
    pub async fn get(&self, id: Uuid) -> Result<Run> {
        self.find(id)
            .await?
            .ok_or_else(|| anyhow!("run {id} not found"))
    }

    /// A task's runs, newest first.
    pub async fn of_issue(&self, issue_id: Uuid) -> Result<Vec<Run>> {
        let rows = newest_first(issue_id).all(&self.db.orm).await?;
        rows.into_iter().map(Run::try_from).collect()
    }

    /// A task's newest run, whatever became of it.
    pub async fn newest_of_issue(&self, issue_id: Uuid) -> Result<Option<Run>> {
        newest_first(issue_id)
            .one(&self.db.orm)
            .await?
            .map(Run::try_from)
            .transpose()
    }

    /// The run that is queued or running on a task. A task has at most one;
    /// were there ever two, this is the newer.
    pub async fn live_on(&self, issue_id: Uuid) -> Result<Option<Run>> {
        newest_first(issue_id)
            .filter(Column::Status.is_in(["queued", "running"]))
            .one(&self.db.orm)
            .await?
            .map(Run::try_from)
            .transpose()
    }

    /// A task's newest successful run. With `published_only`, only a run that
    /// published a head counts. `except` leaves one run out: the one doing
    /// the judging, which cannot be its own subject.
    pub async fn newest_succeeded(
        &self,
        issue_id: Uuid,
        published_only: bool,
        except: Option<Uuid>,
    ) -> Result<Option<Uuid>> {
        let mut query = newest_first(issue_id)
            .select_only()
            .column(Column::Id)
            .filter(Column::Status.eq("succeeded"));
        if published_only {
            query = query.filter(Column::HeadBookmark.is_not_null());
        }
        if let Some(except) = except {
            query = query.filter(Column::Id.ne(except));
        }
        Ok(query.into_tuple().one(&self.db.orm).await?)
    }

    /// The bookmark of the newest head published on a task.
    pub async fn newest_head_bookmark(&self, issue_id: Uuid) -> Result<Option<String>> {
        self.newest_set(issue_id, Column::HeadBookmark).await
    }

    /// The revision of the newest head published on a task.
    pub async fn newest_head_revision(&self, issue_id: Uuid) -> Result<Option<String>> {
        self.newest_set(issue_id, Column::HeadRevision).await
    }

    /// `column` of a task's newest run that has it set.
    async fn newest_set(&self, issue_id: Uuid, column: Column) -> Result<Option<String>> {
        Ok(newest_first(issue_id)
            .select_only()
            .column(column)
            .filter(column.is_not_null())
            .into_tuple()
            .one(&self.db.orm)
            .await?)
    }

    /// How many runs ever worked in a repository.
    pub async fn count_in_repo(&self, repo_id: Uuid) -> Result<i64> {
        let count = Runs::find()
            .filter(Column::RepoId.eq(repo_id))
            .count(&self.db.orm)
            .await?;
        Ok(i64::try_from(count)?)
    }

    /// How an agent's newest run stands: its status and, once it is over,
    /// when it finished, as stored.
    pub async fn last_of_agent(&self, agent_id: Uuid) -> Result<Option<(String, Option<String>)>> {
        Ok(Runs::find()
            .select_only()
            .column(Column::Status)
            .column(Column::FinishedAt)
            .filter(Column::AgentId.eq(agent_id))
            .order_by_desc(Column::CreatedAt)
            .into_tuple()
            .one(&self.db.orm)
            .await?)
    }

    /// How many of a task's runs are live, and how many wrote to a checkout
    /// (published a head or changed a path in a repository): `(live, wrote)`.
    pub async fn live_and_wrote(&self, issue_id: Uuid) -> Result<(i64, i64)> {
        let live = Expr::col(Column::Status).is_in(["queued", "running"]);
        let wrote = Expr::col(Column::RepoId).is_not_null().and(
            Expr::col(Column::HeadBookmark)
                .is_not_null()
                .or(Expr::col(Column::ChangedPaths).ne("[]")),
        );
        let counts = Runs::find()
            .select_only()
            .expr(count_of(live))
            .expr(count_of(wrote))
            .filter(Column::IssueId.eq(issue_id))
            .into_tuple()
            .one(&self.db.orm)
            .await?;
        counts.ok_or_else(|| anyhow!("a sum over runs gave no row"))
    }

    /// A task's two newest runs, newest first: `(agent, status, lost)`, where
    /// `lost` says the run stopped with one of the three `kinds`.
    pub async fn newest_two_with_loss(
        &self,
        issue_id: Uuid,
        kinds: [&str; 3],
    ) -> Result<Vec<(Uuid, String, bool)>> {
        let lost =
            Expr::from(Func::coalesce([Expr::col(Column::StopKind), Expr::val("")])).is_in(kinds);
        let rows: Vec<(Uuid, String, i64)> = newest_first(issue_id)
            .select_only()
            .column(Column::AgentId)
            .column(Column::Status)
            .expr(lost)
            .limit(2)
            .into_tuple()
            .all(&self.db.orm)
            .await?;
        Ok(rows
            .into_iter()
            .map(|(agent, status, lost)| (agent, status, lost != 0))
            .collect())
    }

    /// The names of the agents behind a task's two newest ended runs, newest
    /// first.
    pub async fn last_two_agents(&self, issue_id: Uuid) -> Result<Vec<String>> {
        Ok(newest_first(issue_id)
            .select_only()
            .column(agents::Column::Name)
            .join(JoinType::InnerJoin, runs::Relation::Agents.def())
            .filter(Column::Status.is_in(["succeeded", "failed", "cancelled", "timed_out"]))
            .limit(2)
            .into_tuple()
            .all(&self.db.orm)
            .await?)
    }

    /// When a run was created, as stored.
    pub async fn created_at(&self, id: Uuid) -> Result<Option<String>> {
        Ok(Runs::find_by_id(id)
            .select_only()
            .column(Column::CreatedAt)
            .into_tuple()
            .one(&self.db.orm)
            .await?)
    }
}

/// A task's runs, newest first.
fn newest_first(issue_id: Uuid) -> Select<Runs> {
    Runs::find()
        .filter(Column::IssueId.eq(issue_id))
        .order_by_desc(Column::CreatedAt)
}

/// An update of one run.
fn update(id: Uuid) -> UpdateMany<Runs> {
    Runs::update_many().filter(Column::Id.eq(id))
}

/// How many rows meet `condition`, zero over none.
fn count_of(condition: Expr) -> Expr {
    Func::coalesce([Func::sum(condition).into(), Expr::val(0)]).into()
}

mod active;
mod archive;
mod attempts;
mod life;
mod measured;
mod queue;
mod queued_tasks;
mod reports;
mod rooms;
mod rows;
mod spend;
mod sums;
mod turn;

pub use active::ActiveRun;
pub use archive::{delete_events_batch, mark_events_archived, Unarchived};
pub use life::{DiffSize, Finished, Hold, NewRun};
pub use measured::{Measured, Resources};
pub use queued_tasks::QueuedTask;
pub use reports::{Ended, Listed, RunEvent};
pub use spend::RunMetrics;
pub use sums::Sums;
pub use turn::{Returned, TurnResult};

#[cfg(test)]
mod tests;

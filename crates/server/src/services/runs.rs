//! Runs: one agent's turn on a task. This file reads them, `life.rs` holds
//! what the server writes on a run from queue to end, `queue.rs` holds what
//! the scheduler reads and writes, `turn.rs` holds what a run says while it
//! works, `reports.rs` holds the lists and sums screens read,
//! `archive.rs` moves an ended run's events out of the table,
//! `active.rs` holds what an update reads before it takes the queue,
//! and `rooms.rs` what a run started light does to get build room.

use crate::db::Db;
use crate::model::Run;
use anyhow::{anyhow, Result};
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
        Ok(sqlx::query_as::<_, Run>("select * from runs where id = ?")
            .bind(id)
            .fetch_optional(&self.db.pool)
            .await?)
    }

    /// One run. An error when there is no such run.
    pub async fn get(&self, id: Uuid) -> Result<Run> {
        self.find(id)
            .await?
            .ok_or_else(|| anyhow!("run {id} not found"))
    }

    /// A task's runs, newest first.
    pub async fn of_issue(&self, issue_id: Uuid) -> Result<Vec<Run>> {
        Ok(sqlx::query_as::<_, Run>(
            "select * from runs where issue_id = ? order by created_at desc",
        )
        .bind(issue_id)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// A task's newest run, whatever became of it.
    pub async fn newest_of_issue(&self, issue_id: Uuid) -> Result<Option<Run>> {
        Ok(sqlx::query_as::<_, Run>(
            "select * from runs where issue_id = ? order by created_at desc limit 1",
        )
        .bind(issue_id)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// The run that is queued or running on a task. A task has at most one;
    /// were there ever two, this is the newer.
    pub async fn live_on(&self, issue_id: Uuid) -> Result<Option<Run>> {
        Ok(sqlx::query_as::<_, Run>(
            "select * from runs where issue_id = ? and status in ('queued', 'running')
              order by created_at desc limit 1",
        )
        .bind(issue_id)
        .fetch_optional(&self.db.pool)
        .await?)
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
        let query = if published_only {
            "select id from runs
              where issue_id = ? and status = 'succeeded'
                and head_bookmark is not null and id is not ?
              order by created_at desc limit 1"
        } else {
            "select id from runs
              where issue_id = ? and status = 'succeeded' and id is not ?
              order by created_at desc limit 1"
        };
        Ok(sqlx::query_scalar::<_, Uuid>(query)
            .bind(issue_id)
            .bind(except)
            .fetch_optional(&self.db.pool)
            .await?)
    }

    /// The bookmark of the newest head published on a task.
    pub async fn newest_head_bookmark(&self, issue_id: Uuid) -> Result<Option<String>> {
        Ok(sqlx::query_scalar::<_, String>(
            "select head_bookmark from runs where issue_id = ? and head_bookmark is not null \
             order by created_at desc limit 1",
        )
        .bind(issue_id)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// The revision of the newest head published on a task.
    pub async fn newest_head_revision(&self, issue_id: Uuid) -> Result<Option<String>> {
        Ok(sqlx::query_scalar::<_, String>(
            "select head_revision from runs where issue_id = ? and head_revision is not null \
             order by created_at desc limit 1",
        )
        .bind(issue_id)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// How many runs ever worked in a repository.
    pub async fn count_in_repo(&self, repo_id: Uuid) -> Result<i64> {
        Ok(
            sqlx::query_scalar("select count(*) from runs where repo_id = ?")
                .bind(repo_id)
                .fetch_one(&self.db.pool)
                .await?,
        )
    }

    /// How an agent's newest run stands: its status and, once it is over,
    /// when it finished, as stored.
    pub async fn last_of_agent(&self, agent_id: Uuid) -> Result<Option<(String, Option<String>)>> {
        Ok(sqlx::query_as(
            "select status, finished_at from runs where agent_id = ? order by created_at desc limit 1",
        )
        .bind(agent_id)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// How many of a task's runs are live, and how many wrote to a checkout
    /// (published a head or changed a path in a repository): `(live, wrote)`.
    pub async fn live_and_wrote(&self, issue_id: Uuid) -> Result<(i64, i64)> {
        Ok(sqlx::query_as(
            "select coalesce(sum(status in ('queued', 'running')), 0),
                    coalesce(sum(repo_id is not null and (head_bookmark is not null or changed_paths <> '[]')), 0)
               from runs where issue_id = ?",
        )
        .bind(issue_id)
        .fetch_one(&self.db.pool)
        .await?)
    }

    /// A task's two newest runs, newest first: `(agent, status, lost)`, where
    /// `lost` says the run stopped with one of the three `kinds`.
    pub async fn newest_two_with_loss(
        &self,
        issue_id: Uuid,
        kinds: [&str; 3],
    ) -> Result<Vec<(Uuid, String, bool)>> {
        Ok(sqlx::query_as(
            "select agent_id, status, coalesce(stop_kind, '') in (?, ?, ?) from runs
              where issue_id = ? order by created_at desc limit 2",
        )
        .bind(kinds[0])
        .bind(kinds[1])
        .bind(kinds[2])
        .bind(issue_id)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// The names of the agents behind a task's two newest ended runs, newest
    /// first.
    pub async fn last_two_agents(&self, issue_id: Uuid) -> Result<Vec<String>> {
        Ok(sqlx::query_scalar(
            "select agents.name from runs join agents on agents.id = runs.agent_id
              where runs.issue_id = ? and runs.status in ('succeeded', 'failed', 'cancelled', 'timed_out')
              order by runs.created_at desc limit 2",
        )
        .bind(issue_id)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// When a run was created, as stored.
    pub async fn created_at(&self, id: Uuid) -> Result<Option<String>> {
        Ok(
            sqlx::query_scalar("select created_at from runs where id = ?")
                .bind(id)
                .fetch_optional(&self.db.pool)
                .await?,
        )
    }
}

mod active;
mod archive;
mod life;
mod queue;
mod reports;
mod rooms;
mod turn;

pub use active::ActiveRun;
pub use archive::{delete_events_batch, mark_events_archived, Unarchived};
pub use life::{DiffSize, Finished, Hold, NewRun, RunMetrics};
#[cfg(test)]
pub(crate) use queue::FAMILY_UNDERWAY;
pub use queue::{Measured, QueuedTask, Resources};
pub use reports::{Ended, Listed, RunEvent, Sums};
pub use turn::{Returned, TurnResult};

#[cfg(test)]
mod tests;

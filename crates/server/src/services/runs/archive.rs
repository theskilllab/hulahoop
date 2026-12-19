//! Moving an ended run's events out of `run_events` into its folder, and
//! reading them back from wherever they are. The file format is
//! `event_archive.rs`; the order of the move is `engine/event_archive.rs`.

use super::reports::RunEvent;
use super::RunService;
use crate::event_archive;
use crate::event_archive::StoredEvent;
use crate::services::stored::row_limit;
use anyhow::{Context, Result};
use chrono::{DateTime, NaiveDateTime, Utc};
use hulahoop_entity::prelude::{RunEvents, Runs};
use hulahoop_entity::{run_events, runs};
use runs::Column;
use sea_orm::sea_query::{Expr, ExprTrait, Func, Query};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect};
use sqlx::SqliteConnection;
use std::path::PathBuf;
use tokio::task;
use uuid::Uuid;

/// Where a run's events are: its folder, and whether they have moved there.
struct Whereabouts {
    artifact_dir: PathBuf,
    archived: bool,
}

/// An ended run whose events have not moved yet.
#[derive(Debug)]
pub struct Unarchived {
    pub id: Uuid,
    pub artifact_dir: String,
}

impl RunService<'_> {
    /// Up to `limit` runs that ended before `cutoff` and still keep their
    /// events in the table, oldest first.
    pub async fn ended_unarchived(
        &self,
        cutoff: DateTime<Utc>,
        limit: i64,
    ) -> Result<Vec<Unarchived>> {
        let ended = Func::coalesce([
            Expr::col((Runs, Column::FinishedAt)),
            Expr::col((Runs, Column::CreatedAt)),
        ]);
        let rows: Vec<(Uuid, String)> = Runs::find()
            .select_only()
            .column(Column::Id)
            .column(Column::ArtifactDir)
            .filter(Column::EventsArchivedAt.is_null())
            .filter(Column::Status.is_not_in(["queued", "running"]))
            .filter(Expr::from(ended).lt(cutoff.to_rfc3339()))
            .order_by_asc(Column::CreatedAt)
            .limit(row_limit(limit))
            .into_tuple()
            .all(&self.db.orm)
            .await?;
        Ok(rows
            .into_iter()
            .map(|(id, artifact_dir)| Unarchived { id, artifact_dir })
            .collect())
    }

    /// Up to `limit` of a run's stored events after `after_seq`, in order.
    pub async fn events_page(
        &self,
        id: Uuid,
        after_seq: i64,
        limit: i64,
    ) -> Result<Vec<StoredEvent>> {
        let rows = RunEvents::find()
            .filter(run_events::Column::RunId.eq(id))
            .filter(run_events::Column::Seq.gt(after_seq))
            .order_by_asc(run_events::Column::Seq)
            .limit(row_limit(limit))
            .all(&self.db.orm)
            .await?;
        Ok(rows.into_iter().map(StoredEvent::from).collect())
    }

    /// Runs marked as moved that still have rows: a move cut off between the
    /// mark and the last delete.
    pub async fn archived_with_rows(&self) -> Result<Vec<Uuid>> {
        let rows = Query::select()
            .expr(Expr::val(1))
            .from(RunEvents)
            .and_where(Expr::col((RunEvents, run_events::Column::RunId)).equals((Runs, Column::Id)))
            .to_owned();
        Ok(Runs::find()
            .select_only()
            .column(Column::Id)
            .filter(Column::EventsArchivedAt.is_not_null())
            .filter(Expr::exists(rows))
            .into_tuple()
            .all(&self.db.orm)
            .await?)
    }

    async fn whereabouts(&self, id: Uuid) -> Result<Option<Whereabouts>> {
        let row: Option<(String, Option<String>)> = Runs::find_by_id(id)
            .select_only()
            .column(Column::ArtifactDir)
            .column(Column::EventsArchivedAt)
            .into_tuple()
            .one(&self.db.orm)
            .await?;
        Ok(row.map(|(dir, archived)| Whereabouts {
            artifact_dir: PathBuf::from(dir),
            archived: archived.is_some(),
        }))
    }

    /// The run's events from its archive file when they have moved there,
    /// else `None`. A reader asks after reading the table: the mark is set
    /// before the first row is deleted, so a run moved meanwhile, or partly
    /// deleted, is then read whole from its file.
    pub(super) async fn archived_events(&self, id: Uuid) -> Result<Option<Vec<StoredEvent>>> {
        match self.whereabouts(id).await? {
            Some(place) if place.archived => Ok(Some(read_file(place.artifact_dir).await?)),
            _ => Ok(None),
        }
    }
}

/// Marks a run's events as moved. Through a connection of the move's own, so
/// the write is not announced to every watcher.
// sqlx: runs on the quiet connection (db/quiet.rs), which has no change hooks; SeaORM only reaches the pool.
pub async fn mark_events_archived(conn: &mut SqliteConnection, id: Uuid) -> Result<()> {
    sqlx::query("update runs set events_archived_at = ? where id = ?")
        .bind(Utc::now().to_rfc3339())
        .bind(id)
        .execute(conn)
        .await?;
    Ok(())
}

/// Deletes up to `limit` of a run's rows; how many went.
// sqlx: runs on the quiet connection (db/quiet.rs), which has no change hooks; SeaORM only reaches the pool.
pub async fn delete_events_batch(conn: &mut SqliteConnection, id: Uuid, limit: i64) -> Result<u64> {
    let done = sqlx::query(
        "delete from run_events where rowid in
         (select rowid from run_events where run_id = ? limit ?)",
    )
    .bind(id)
    .bind(limit)
    .execute(conn)
    .await?;
    Ok(done.rows_affected())
}

async fn read_file(dir: PathBuf) -> Result<Vec<StoredEvent>> {
    let shown = dir.display().to_string();
    task::spawn_blocking(move || event_archive::read(&dir))
        .await?
        .with_context(|| format!("reading the events archived in {shown}"))
}

/// An archived event as `runEvents` returns it.
pub(super) fn to_run_event(run_id: Uuid, event: StoredEvent) -> RunEvent {
    RunEvent {
        id: event.id,
        run_id,
        seq: event.seq,
        kind: event.kind,
        payload: event.payload,
        created_at: parse_stored_time(&event.created_at),
    }
}

/// A stored timestamp, read as sqlx reads one from the column: RFC 3339, or
/// SQLite's own `YYYY-MM-DD HH:MM:SS` taken as UTC.
fn parse_stored_time(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .map(|time| time.with_timezone(&Utc))
        .or_else(|_| {
            NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S%.f").map(|time| time.and_utc())
        })
        .unwrap_or_default()
}

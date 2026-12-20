//! The database file itself: how much of it is in use, and giving back the
//! pages that are not.

use crate::db::Db;
use anyhow::Result;
use sqlx::SqliteConnection;

/// How the database file's pages split.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sizes {
    /// Bytes on free pages, which SQLite reuses but never returns on its own.
    pub free: u64,
    /// Bytes on pages that hold data.
    pub used: u64,
}

/// Reads the file's sizes and shrinks it. It holds the database.
pub struct StorageService<'a> {
    db: &'a Db,
}

impl<'a> StorageService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// The free and used bytes of the database file.
    pub async fn sizes(&self) -> Result<Sizes> {
        // sqlx: pragmas (page_count, freelist_count, page_size) have no entity.
        let (pages, free, size): (i64, i64, i64) = sqlx::query_as(
            "select (select page_count from pragma_page_count),
                    (select freelist_count from pragma_freelist_count),
                    (select page_size from pragma_page_size)",
        )
        .fetch_one(&self.db.pool)
        .await?;
        let bytes = |count: i64| count.max(0) as u64 * size.max(0) as u64;
        Ok(Sizes {
            free: bytes(free),
            used: bytes(pages - free),
        })
    }
}

/// Rewrites the database without its free pages. It copies only the pages in
/// use, so it needs about twice the live data on disk, not twice the file.
/// In WAL mode the result sits in the WAL until [`truncate_wal`].
// sqlx: vacuum, on the quiet connection (db/quiet.rs); SeaORM only reaches the pool.
pub async fn vacuum(conn: &mut SqliteConnection) -> Result<()> {
    sqlx::query("vacuum").execute(conn).await?;
    Ok(())
}

/// Copies the WAL into the database file and empties it, which is when a
/// vacuumed file shrinks on disk. An error when a reader kept it from
/// finishing, so the caller tries again later.
// sqlx: a pragma, on the quiet connection (db/quiet.rs); SeaORM only reaches the pool.
pub async fn truncate_wal(conn: &mut SqliteConnection) -> Result<()> {
    let (busy, _, _): (i64, i64, i64) = sqlx::query_as("pragma wal_checkpoint(truncate)")
        .fetch_one(conn)
        .await?;
    anyhow::ensure!(busy == 0, "the WAL checkpoint was busy");
    Ok(())
}

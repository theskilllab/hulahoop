//! Tests start a new database from one migrated copy.
//!
//! Most tests open a database of their own, and running every migration on
//! each took most of the suite's time. Here the migrations run once, into a
//! copy kept in the checkout's `target` folder, and a new database starts as
//! that copy. `Db::open` then finds every migration applied and goes on as
//! it always does.
//!
//! The copy is not in the temp folder: tests give the servers they start a
//! temp folder and a home of their own, and some check that both are left
//! empty.
//!
//! Only a debug build has this module, and it does nothing unless nextest
//! is running the process (`NEXTEST` is set): a release never contains it
//! and a server started by hand never takes this path. A database that
//! already exists is never replaced, and anything that goes wrong here
//! leaves the ordinary way, where `Db::open` runs the migrations itself.

use super::{migrate, migrations};
use anyhow::Context;
use hulahoop_migration::SOURCES;
use sqlx::migrate::Migrator;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode};
use sqlx::{ConnectOptions, Connection};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::{Duration, SystemTime};
use std::{env, fs};
use uuid::Uuid;

/// Where the copies are kept: beside the build, which belongs to the
/// checkout whose migrations they hold and is not under version control.
const FOLDER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/test-databases");

/// What every copy's file name starts with.
const PREFIX: &str = "migrated-";

/// A copy nobody has made for this long belongs to migrations no checkout
/// has any more, and goes when a new one is made.
const STALE_AFTER: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// Starts the new database `file` from the migrated copy, when nextest runs
/// this process and `file` is not there yet.
pub(super) async fn start(file: &Path) {
    if env::var_os("NEXTEST").is_none() {
        return;
    }
    let copy = copy_for(&migrations(), SOURCES);
    start_from(&copy, file).await;
}

/// Starts `file` from `copy`, making `copy` first when it is missing.
async fn start_from(copy: &Path, file: &Path) {
    if file.exists() {
        return;
    }
    if !copy.exists() && make(copy).await.is_err() {
        return;
    }
    // A partial file would be read as a damaged database; none at all is
    // read as a first start.
    if fs::copy(copy, file).is_err() {
        let _ = fs::remove_file(file);
    }
}

/// Where the copy for these migrations is kept. The name carries every SQL
/// migration's version and checksum and the SeaORM migrations' `sources`
/// hash, so a checkout with other migrations uses another copy.
fn copy_for(migrations: &Migrator, sources: &str) -> PathBuf {
    let mut hasher = DefaultHasher::new();
    for migration in migrations.iter() {
        migration.version.hash(&mut hasher);
        migration.checksum.hash(&mut hasher);
    }
    sources.hash(&mut hasher);
    Path::new(FOLDER).join(format!("{PREFIX}{:016x}.sqlite", hasher.finish()))
}

/// Runs the migrations into a database of its own and moves it to `copy`.
/// The move replaces in one step, so two processes making the same copy at
/// once both leave a whole file, and a reader never sees half of one.
async fn make(copy: &Path) -> anyhow::Result<()> {
    // Made beside the copy, so the move stays on one file system.
    let folder = copy
        .parent()
        .context("the copy has no folder")?
        .join(format!("making-{}", Uuid::now_v7()));
    fs::create_dir_all(&folder)?;
    let made = migrated(&folder.join("db.sqlite")).await;
    let moved = made.and_then(|file| Ok(fs::rename(file, copy)?));
    let _ = fs::remove_dir_all(&folder);
    moved?;
    forget_stale(copy);
    Ok(())
}

/// A migrated database at `file`, with nothing left in its write-ahead log:
/// the copy is one file, so what the log holds would be lost.
async fn migrated(file: &Path) -> anyhow::Result<PathBuf> {
    let options = SqliteConnectOptions::from_str(&format!("sqlite://{}", file.display()))?
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal);
    migrate(&options).await?;
    let mut connection = options.connect().await?;
    // sqlx: a pragma, on a bare connection outside the pool.
    sqlx::query("pragma wal_checkpoint(truncate)")
        .execute(&mut connection)
        .await?;
    connection.close().await?;
    Ok(file.to_path_buf())
}

/// Removes the copies beside `kept` that nothing has made for a long time.
fn forget_stale(kept: &Path) {
    let Some(folder) = kept.parent() else {
        return;
    };
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if path == kept || !name.starts_with(PREFIX) || !name.ends_with(".sqlite") {
            continue;
        }
        let age = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| SystemTime::now().duration_since(modified).ok());
        if age.is_some_and(|age| age > STALE_AFTER) {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests;

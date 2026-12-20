//! A database for one test, removed when the test ends.

use crate::db::Db;
use std::env;
use std::fs;
use std::ops::Deref;
use std::path::PathBuf;
use uuid::Uuid;

/// A fresh database in its own directory under the temp folder. It is used
/// wherever a `&Db` is wanted, and its directory is deleted when it goes out
/// of scope: a test that left its database behind fills the disk over many
/// runs.
pub struct TestDb {
    db: Db,
    directory: PathBuf,
}

impl TestDb {
    /// An empty database with its local workspace, and that workspace's id.
    /// `tag` goes in the directory's name, to tell which tests left one if a
    /// run is killed before it can clean up.
    pub async fn new(tag: &str) -> (TestDb, Uuid) {
        let directory = env::temp_dir().join(format!("hulahoop-{tag}-{}", Uuid::now_v7()));
        let db = Db::open(&directory).await.unwrap();
        let workspace = db.seed_local().await.unwrap();
        (TestDb { db, directory }, workspace)
    }

    /// A migrated database with no row at all, not even the local
    /// workspace: for tests of what writes the first rows.
    pub async fn bare(tag: &str) -> TestDb {
        let directory = env::temp_dir().join(format!("hulahoop-{tag}-{}", Uuid::now_v7()));
        let db = Db::open(&directory).await.unwrap();
        TestDb { db, directory }
    }
}

impl Deref for TestDb {
    type Target = Db;

    fn deref(&self) -> &Db {
        &self.db
    }
}

impl Drop for TestDb {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

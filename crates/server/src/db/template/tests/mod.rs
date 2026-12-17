//! A new database started from the migrated copy holds what the migrations
//! give, shares nothing with another, and never replaces one that exists.

use super::{copy_for, start_from};
use crate::db::{migrate, migrations, Db};
use hulahoop_migration::{names, Migrator as SeaMigrator, SOURCES};
use sqlx::migrate::Migrator;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode};
use sqlx::{ConnectOptions, SqliteConnection};
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::{env, fs};
use uuid::Uuid;

/// A folder for one test, removed when the test ends.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Folder {
        let path = env::temp_dir().join(format!("hulahoop-template-test-{}", Uuid::now_v7()));
        fs::create_dir_all(&path).unwrap();
        Folder(path)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn options(file: &Path) -> SqliteConnectOptions {
    SqliteConnectOptions::from_str(&format!("sqlite://{}", file.display()))
        .unwrap()
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
}

async fn connect(file: &Path) -> SqliteConnection {
    options(file).connect().await.unwrap()
}

/// Every table, index and trigger as it was created, and every migration
/// recorded as applied.
async fn schema(file: &Path) -> (Vec<(String, Option<String>)>, Vec<i64>) {
    let mut connection = connect(file).await;
    let objects = sqlx::query_as("select name, sql from sqlite_master order by name")
        .fetch_all(&mut connection)
        .await
        .unwrap();
    let versions = sqlx::query_scalar("select version from _sqlx_migrations order by version")
        .fetch_all(&mut connection)
        .await
        .unwrap();
    (objects, versions)
}

#[tokio::test]
async fn a_database_from_the_copy_holds_what_the_migrations_give() {
    let folder = Folder::new();
    let slow = folder.file("slow.sqlite");
    migrate(&options(&slow)).await.unwrap();

    let fast = folder.file("fast.sqlite");
    start_from(&folder.file("copy.sqlite"), &fast).await;

    let (objects, versions) = schema(&fast).await;
    assert_eq!(versions.len(), migrations().iter().count());
    assert_eq!((objects, versions), schema(&slow).await);
}

#[tokio::test]
async fn two_databases_from_one_copy_share_nothing() {
    let folder = Folder::new();
    let copy = folder.file("copy.sqlite");
    let (first, second) = (folder.file("first.sqlite"), folder.file("second.sqlite"));
    start_from(&copy, &first).await;
    start_from(&copy, &second).await;

    sqlx::query("create table only_in_the_first (x integer)")
        .execute(&mut connect(&first).await)
        .await
        .unwrap();

    let name = "only_in_the_first";
    let has = |objects: Vec<(String, Option<String>)>| objects.iter().any(|(n, _)| n == name);
    assert!(has(schema(&first).await.0));
    assert!(!has(schema(&second).await.0));
    assert!(
        !has(schema(&copy).await.0),
        "the copy itself is not written"
    );
}

#[tokio::test]
async fn a_database_that_exists_is_not_replaced() {
    let folder = Folder::new();
    let (copy, mine) = (folder.file("copy.sqlite"), folder.file("mine.sqlite"));
    fs::write(&mine, b"mine").unwrap();

    start_from(&copy, &mine).await;

    assert_eq!(fs::read(&mine).unwrap(), b"mine");
    assert!(!copy.exists(), "nothing was made for it either");
}

#[tokio::test]
async fn a_copy_that_cannot_be_made_leaves_a_first_start() {
    let folder = Folder::new();
    // A file where the copy's folder should be: nothing can be made in it.
    let blocker = folder.file("blocker");
    fs::write(&blocker, b"").unwrap();
    let data = folder.file("data");
    fs::create_dir_all(&data).unwrap();
    let file = data.join("x.sqlite");

    start_from(&blocker.join("copy.sqlite"), &file).await;

    assert!(!file.exists(), "no partial database is left");
    let db = Db::open(&data).await.expect("the ordinary way still opens");
    let applied: i64 = sqlx::query_scalar("select count(*) from _sqlx_migrations")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(applied as usize, migrations().iter().count());
}

#[test]
fn other_migrations_get_another_copy() {
    let full = migrations();
    let fewer = Migrator {
        migrations: Cow::Owned(full.iter().skip(1).cloned().collect()),
        ..migrations()
    };

    assert_ne!(copy_for(&full, SOURCES), copy_for(&fewer, SOURCES));
    assert_eq!(copy_for(&full, SOURCES), copy_for(&migrations(), SOURCES));
}

/// A SeaORM migration has no checksum; the copy follows its sources instead,
/// so editing one that has not merged does not leave tests on a stale schema.
#[test]
fn other_seaorm_sources_get_another_copy() {
    let full = migrations();
    let edited = format!("{SOURCES}-edited");

    assert_ne!(copy_for(&full, SOURCES), copy_for(&full, &edited));
}

#[tokio::test]
async fn a_database_from_the_copy_holds_both_kinds_of_migration() {
    let folder = Folder::new();
    let fast = folder.file("fast.sqlite");
    start_from(&folder.file("copy.sqlite"), &fast).await;

    let applied: Vec<String> =
        sqlx::query_scalar("select version from seaql_migrations order by version")
            .fetch_all(&mut connect(&fast).await)
            .await
            .expect("the copy has SeaORM's table");
    assert_eq!(applied, names::<SeaMigrator>());
}

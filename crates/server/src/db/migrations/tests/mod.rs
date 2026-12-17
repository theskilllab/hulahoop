//! These tests are about migrating, so they run the migrator by hand.

use super::migrations;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use std::str::FromStr;

mod seaorm;
mod uuid_text;

/// A file that starts with `-- no-transaction` must still run inside a
/// transaction: outside one, its closing `PRAGMA foreign_keys = ON` holds for
/// the rest of the run and later table rebuilds cascade into their children.
#[test]
fn no_migration_runs_outside_a_transaction() {
    let outside: Vec<i64> = migrations()
        .iter()
        .filter(|migration| migration.no_tx)
        .map(|migration| migration.version)
        .collect();
    assert_eq!(outside, Vec::<i64>::new(), "migrations with no_tx set");
}

#[tokio::test]
async fn foreign_keys_stay_off_for_the_whole_run() {
    let options = SqliteConnectOptions::from_str("sqlite::memory:")
        .expect("options")
        .foreign_keys(false);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .expect("pool");
    migrations().run(&pool).await.expect("every migration");
    let enforced: i64 = sqlx::query_scalar("pragma foreign_keys")
        .fetch_one(&pool)
        .await
        .expect("pragma");
    assert_eq!(enforced, 0, "foreign keys after a full run");
}

/// A database already migrated stores these checksums; a different value
/// makes it refuse to open. Taken from sqlx 0.8.6 (the file's SHA-384).
#[test]
fn the_same_checksums_as_before() {
    let expected = [
        (
            1,
            "be0fd3aad0efba8788944512dc84c825c54b3d9df58e8c6869ab932e4be620877cb1d3d189c307b50e51ebf3651e8cbf",
        ),
        (
            23,
            "436bacc43de865bd5b24b6782cb1d6136f238221fad84b0a583a2a02283163b142d75ac85304c2b600d3d33d863325df",
        ),
        (
            89,
            "143f2c92a31f911f98b5ad42e329a1340d5bb8ebea6d7fd7249c69d34c6b972dec1c84a266e8fe19c3cefe3b8b76eb06",
        ),
    ];
    let migrator = migrations();
    for (version, checksum) in expected {
        let migration = migrator
            .iter()
            .find(|migration| migration.version == version)
            .unwrap_or_else(|| panic!("migration {version}"));
        assert_eq!(
            hex::encode(&*migration.checksum),
            checksum,
            "migration {version}"
        );
    }
}

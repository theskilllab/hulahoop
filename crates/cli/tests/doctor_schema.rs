//! Acceptance tests for the schema version `hulahoop doctor` reports: how many
//! migrations the data directory has applied, and the newest one this binary
//! knows, counting both kinds (SQL, then SeaORM). A data directory that is
//! ahead of the binary is a failure; one a released version left has the
//! SeaORM migrations waiting.
//!
//! The binary is run for real against a temporary data directory. Prerequisite
//! probes (jj, pi, ...) may fail on a bare machine, so the passing case asserts
//! on the output, never on the exit code.

use hulahoop_core::contract;
use hulahoop_server::db::{migrations, Db};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::{env, fs, process};

/// The newest migration this binary knows: the newest SeaORM migration in
/// `crates/migration/src`, which runs after every SQL one. Read from the
/// directory so a new migration moves this test with it.
fn newest_known() -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../migration/src");
    fs::read_dir(dir)
        .expect("read crates/migration/src")
        .filter_map(|entry| {
            let name = entry.ok()?.file_name().into_string().ok()?;
            let stem = name.strip_suffix(".rs")?;
            (stem.starts_with('m') && stem[1..].starts_with(|c: char| c.is_ascii_digit()))
                .then(|| stem.to_string())
        })
        .max()
        .expect("at least one SeaORM migration")
}

fn data_dir(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = env::temp_dir().join(format!(
        "hulahoop-doctor-{tag}-{}-{}",
        process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = fs::remove_dir_all(&dir);
    dir
}

/// Open the database the way the server does, so every known migration is applied.
async fn migrated(dir: &Path) -> Db {
    Db::open(dir).await.expect("open db")
}

/// Both kinds: the SQL migrations and the SeaORM ones.
async fn applied(db: &Db) -> i64 {
    sqlx::query_scalar(
        "select (select count(*) from _sqlx_migrations) + (select count(*) from seaql_migrations)",
    )
    .fetch_one(&db.pool)
    .await
    .expect("count migrations")
}

fn doctor(dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_hulahoop"))
        .arg("doctor")
        .env("HULAHOOP_DATA", dir)
        .output()
        .expect("run hulahoop doctor")
}

fn text(output: &Output) -> String {
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// Criterion 1.
#[tokio::test]
async fn doctor_prints_the_applied_count_and_the_newest_known_migration() {
    let dir = data_dir("report");
    let db = migrated(&dir).await;
    let count = applied(&db).await;
    let newest = newest_known();
    db.pool.close().await;

    let out = text(&doctor(&dir));
    assert!(
        out.contains(&count.to_string()),
        "applied count {count} missing:\n{out}"
    );
    assert!(
        out.contains(&newest),
        "newest known {newest} missing:\n{out}"
    );
    assert!(out.contains("migration"), "no schema line:\n{out}");
    assert!(!out.contains("waiting"), "nothing is waiting:\n{out}");
    // The existing lines survive. `jj` is asked of every install; `nix` is
    // only asked when a repository uses the flake, and this one has none.
    assert!(out.contains("jj"), "prerequisite lines are gone:\n{out}");
}

/// Criteria 2 and 3.
#[tokio::test]
async fn doctor_fails_when_the_data_dir_has_a_migration_the_binary_lacks() {
    let dir = data_dir("unknown");
    let db = migrated(&dir).await;
    let newest = newest_known();
    let newest_sql = migrations().iter().map(|m| m.version).max().unwrap();
    for version in [newest_sql + 24, newest_sql + 25] {
        sqlx::query(
            "insert into _sqlx_migrations \
             (version, description, success, checksum, execution_time) \
             values (?, 'from a newer binary', 1, x'00', 0)",
        )
        .bind(version)
        .execute(&db.pool)
        .await
        .expect("insert unknown migration");
    }
    let count = applied(&db).await;
    db.pool.close().await;

    let output = doctor(&dir);
    let out = text(&output);
    assert!(!output.status.success(), "doctor exited 0:\n{out}");
    assert!(
        out.contains(&newest),
        "newest known {newest} missing:\n{out}"
    );
    assert!(
        out.contains(&format!("{count} migrations applied")),
        "applied count {count} missing:\n{out}"
    );
}

/// A SeaORM migration from a newer binary is as much a failure as a SQL one.
#[tokio::test]
async fn doctor_fails_when_the_data_dir_has_a_seaorm_migration_the_binary_lacks() {
    let dir = data_dir("seaorm-unknown");
    let db = migrated(&dir).await;
    sqlx::query(
        "insert into seaql_migrations (version, applied_at) \
         values ('m29991231_000001_from_a_newer_binary', 0)",
    )
    .execute(&db.pool)
    .await
    .expect("insert unknown SeaORM migration");
    db.pool.close().await;

    let output = doctor(&dir);
    let out = text(&output);
    assert!(!output.status.success(), "doctor exited 0:\n{out}");
    assert!(
        out.contains(&newest_known()),
        "newest known {} missing:\n{out}",
        newest_known()
    );
}

/// A data directory a released version left: SQL migrations only. Doctor
/// says the SeaORM ones are waiting, which is not a failure.
#[tokio::test]
async fn doctor_says_how_many_migrations_are_waiting() {
    let dir = data_dir("waiting");
    let file = contract::database_file(&dir);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let options = SqliteConnectOptions::from_str(&format!("sqlite://{}", file.display()))
        .unwrap()
        .create_if_missing(true)
        .foreign_keys(false);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .unwrap();
    migrations().run(&pool).await.expect("the SQL migrations");
    pool.close().await;

    let out = text(&doctor(&dir));
    let line = out
        .lines()
        .find(|line| line.contains("schema"))
        .unwrap_or_else(|| panic!("no schema line:\n{out}"));
    assert!(line.starts_with("ok"), "waiting is not a failure: {line}");
    assert!(line.contains("waiting"), "{line}");
    assert!(line.contains(&newest_known()), "{line}");
}

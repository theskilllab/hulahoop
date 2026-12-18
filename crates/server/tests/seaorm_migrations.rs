//! New database changes are SeaORM migrations in `crates/migration`, applied
//! at start after every SQL migration. A new database and an upgraded one end
//! the same, the backup is taken before them, and the rules are written down.
//!
//! These tests are about migrating: the upgraded side runs the SQL
//! migrations by hand, as a released version left its database.

use hulahoop_core::contract;
use hulahoop_migration::{names, Migrator};
use hulahoop_server::db::{migrations, Db};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::SqlitePool;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::{env, fs};
use uuid::Uuid;

/// The SeaORM migration the crate starts with; it changes nothing.
const BEGIN: &str = "m20261217_000001_seaorm_migrations_begin";

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
}

fn scratch(tag: &str) -> PathBuf {
    let dir = env::temp_dir().join(format!("hulahoop-seaorm-{tag}-{}", Uuid::now_v7()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Every table, index and trigger as it was created.
async fn schema(pool: &SqlitePool) -> Vec<(String, String, String, Option<String>)> {
    sqlx::query_as(
        "select type, name, tbl_name, sql from sqlite_schema \
         where name not like 'sqlite\\_%' escape '\\' order by type, name",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn seaorm_applied(pool: &SqlitePool) -> Vec<String> {
    sqlx::query_scalar("select version from seaql_migrations order by version")
        .fetch_all(pool)
        .await
        .unwrap_or_else(|e| panic!("no seaql_migrations table: {e}"))
}

/// A data directory as every released version leaves it: the SQL migrations
/// applied, nothing of SeaORM's, and a row in it.
async fn released(dir: &Path) {
    let file = contract::database_file(dir);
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
    sqlx::query(
        "insert into users (id, name, email, created_at) values (?, 'kept', null, '2026-01-01')",
    )
    .bind(Uuid::now_v7())
    .execute(&pool)
    .await
    .unwrap();
    pool.close().await;
}

/// `HULAHOOP_UPGRADE_FROM=<data dir>` upgrades a copy of a real database
/// instead; the folder itself is never opened for writing.
fn copy_real(from: &Path, dir: &Path) {
    let source = contract::database_file(from);
    let target = contract::database_file(dir);
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::copy(&source, &target).expect("copy the real database");
    for suffix in ["-wal", "-shm"] {
        let side = PathBuf::from(format!("{}{suffix}", source.display()));
        if side.exists() {
            fs::copy(&side, format!("{}{suffix}", target.display())).unwrap();
        }
    }
}

/// Done-when 1 and 2.
#[tokio::test]
async fn a_new_and_an_upgraded_database_end_with_the_same_schema() {
    let new_dir = scratch("new");
    let new = Db::open(&new_dir).await.expect("a new database");

    let old_dir = scratch("upgraded");
    let real = env::var_os("HULAHOOP_UPGRADE_FROM").map(PathBuf::from);
    match &real {
        Some(from) => copy_real(from, &old_dir),
        None => released(&old_dir).await,
    }
    let upgraded = Db::open(&old_dir).await.expect("the upgrade");

    assert_eq!(
        seaorm_applied(&new.pool).await.first().map(String::as_str),
        Some(BEGIN)
    );
    assert_eq!(
        seaorm_applied(&upgraded.pool).await,
        seaorm_applied(&new.pool).await,
        "the upgrade applies every SeaORM migration a new database has"
    );
    assert_eq!(schema(&upgraded.pool).await, schema(&new.pool).await);
    if real.is_none() {
        let kept: i64 = sqlx::query_scalar("select count(*) from users where name = 'kept'")
            .fetch_one(&upgraded.pool)
            .await
            .unwrap();
        assert_eq!(kept, 1, "the rows survive the upgrade");
    }
    new.pool.close().await;
    upgraded.pool.close().await;
    let _ = fs::remove_dir_all(&new_dir);
    let _ = fs::remove_dir_all(&old_dir);
}

/// Done-when 3 (the backup): the copy is taken before the SeaORM migrations
/// run, so it is the database as the released version left it.
#[tokio::test]
async fn the_backup_is_taken_before_the_seaorm_migrations() {
    let dir = scratch("backup");
    released(&dir).await;

    let db = Db::open(&dir).await.expect("the upgrade");
    assert_eq!(seaorm_applied(&db.pool).await, names::<Migrator>());
    db.pool.close().await;

    let backups: Vec<PathBuf> = fs::read_dir(dir.join("backups"))
        .expect("a backups folder")
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "sqlite"))
        .collect();
    assert_eq!(backups.len(), 1, "{backups:?}");
    let options = SqliteConnectOptions::from_str(&format!("sqlite://{}", backups[0].display()))
        .unwrap()
        .read_only(true);
    let copy = SqlitePool::connect_with(options).await.unwrap();
    let tables: Vec<String> = sqlx::query_scalar(
        "select name from sqlite_schema where name in ('seaql_migrations', '_sqlx_migrations')",
    )
    .fetch_all(&copy)
    .await
    .unwrap();
    assert_eq!(
        tables,
        vec!["_sqlx_migrations".to_string()],
        "the copy predates SeaORM"
    );
    copy.close().await;
    let _ = fs::remove_dir_all(&dir);
}

/// Every `.rs` file under `dir`, recursively.
fn rust_files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
    {
        if entry.is_dir() {
            found.extend(rust_files(&entry));
        } else if entry.extension().is_some_and(|ext| ext == "rs") {
            found.push(entry);
        }
    }
    found
}

/// Done-when 1 and 7: one crate owns the order, and the server and the
/// generator both go through it.
#[test]
fn the_migration_crate_owns_the_order_for_the_server_and_the_generator() {
    let manifest = read(&repository().join("Cargo.toml"));
    assert!(
        manifest.contains("\"crates/migration\""),
        "not a workspace member"
    );
    let crate_manifest = read(&repository().join("crates/migration/Cargo.toml"));
    assert!(
        crate_manifest.contains("name = \"hulahoop-migration\""),
        "{crate_manifest}"
    );
    assert!(
        !repository().join("crates/migration/src/main.rs").exists(),
        "no command that migrates without the backup and the check"
    );

    for crate_name in ["server", "entity-gen"] {
        let cargo = read(&repository().join(format!("crates/{crate_name}/Cargo.toml")));
        assert!(
            cargo.contains("hulahoop-migration"),
            "{crate_name} does not use the crate"
        );
        let src = repository().join(format!("crates/{crate_name}/src"));
        for file in rust_files(&src) {
            assert!(
                !read(&file).contains("sqlx::migrate!"),
                "{} runs the SQL migrations itself",
                file.display()
            );
        }
    }
    let generator = read(&repository().join("crates/entity-gen/src/main.rs"));
    let ignored = generator
        .lines()
        .skip_while(|line| !line.contains("IGNORED_TABLES"))
        .take(3)
        .collect::<String>();
    assert!(
        ignored.contains("seaql_migrations"),
        "the generator would describe it: {ignored}"
    );
    assert!(
        !repository()
            .join("crates/entity/src/seaql_migrations.rs")
            .exists(),
        "SeaORM's bookkeeping is not an entity"
    );
}

/// A screen does not reload because a migration was recorded.
#[test]
fn seaorm_bookkeeping_is_not_a_change_anyone_watches() {
    let changes = read(&repository().join("crates/server/src/changes.rs"));
    let silent = changes
        .split("const SILENT")
        .nth(1)
        .and_then(|rest| rest.split("];").next())
        .expect("SILENT is there");
    assert!(silent.contains("\"seaql_migrations\""), "{silent}");
}

/// Done-when 6 and the docs: how to add a migration start to finish, the
/// rebuild pattern with its tested example, and the rule in AGENTS.md.
#[test]
fn adding_a_migration_and_the_rebuild_pattern_are_written_down() {
    let database = read(&repository().join("docs/DATABASE.md"));
    assert!(
        database.contains("Adding a migration"),
        "no 'Adding a migration' section"
    );
    assert!(
        database.contains("crates/migration"),
        "the docs do not name the crate"
    );
    for step in ["shelves_new", "drop_table", "rename_table", "create_index"] {
        assert!(
            database.contains(step),
            "the rebuild example (the test migration `Rebuild`) lacks `{step}`"
        );
    }

    let agents = read(&repository().join("AGENTS.md"));
    assert!(
        !agents.contains("Migrations are plain SQL"),
        "AGENTS.md still asks for SQL migrations"
    );
    assert!(
        agents.contains("crates/migration"),
        "AGENTS.md does not say where they go"
    );
    assert!(
        agents.contains("Never edit a migration that has been merged"),
        "AGENTS.md lost the rule about merged migrations"
    );

    let standards = read(&repository().join("docs/CODE-STANDARDS.md"));
    let section = standards
        .split("### Migrations")
        .nth(1)
        .and_then(|rest| rest.split("\n### ").next())
        .expect("a Migrations section");
    assert!(
        !section.contains("single baseline"),
        "CODE-STANDARDS.md still says the move waits for a baseline: {section}"
    );
    assert!(section.contains("crates/migration"), "{section}");
}

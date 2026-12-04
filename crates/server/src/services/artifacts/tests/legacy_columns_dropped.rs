//! Migration 0049 drops the single-file columns from `artifacts`. A database
//! that held its files on those columns before 0030 keeps every one of them.

use crate::db::Db;
use crate::services::ArtifactService;
use hulahoop_core::contract;
use serde_json::Value;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions};
use std::str::FromStr;
use std::{env, fs, path};
use uuid::Uuid;

/// The first migration that knows artifacts as documents owning files.
const DOCUMENTS_FROM: i64 = 30;

/// The columns that copied an artifact's one file onto its row.
const DROPPED: [&str; 5] = ["filename", "mime", "size", "sha256", "kind"];

/// A database migrated up to, not including, [`DOCUMENTS_FROM`].
async fn before_documents(directory: &path::Path) -> SqlitePool {
    fs::create_dir_all(directory).unwrap();
    let options = SqliteConnectOptions::from_str(&format!(
        "sqlite://{}",
        contract::database_file(directory).display()
    ))
    .unwrap()
    .create_if_missing(true)
    .foreign_keys(false);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .unwrap();
    let mut before = sqlx::migrate!("./migrations");
    before.migrations = before
        .migrations
        .iter()
        .filter(|migration| migration.version < DOCUMENTS_FROM)
        .cloned()
        .collect::<Vec<_>>()
        .into();
    before.run(&pool).await.unwrap();
    pool
}

/// The owners a legacy artifact points at: a workspace, a milestone in it and a task in it.
struct Owners {
    workspace: Uuid,
    milestone: Uuid,
    issue: Uuid,
}

async fn owners(pool: &SqlitePool) -> Owners {
    let (workspace, milestone, issue) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    sqlx::query("insert into workspaces (id, name, slug, created_at) values (?, 'Legacy', 'legacy', '2026-01-01T00:00:00Z')")
        .bind(workspace).execute(pool).await.unwrap();
    sqlx::query("insert into milestones (id, workspace_id, title, created_at, updated_at) values (?,?, 'v0.1.0', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')")
        .bind(milestone).bind(workspace).execute(pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, created_at, updated_at) values (?,?, 'LEG-1', 1, 'Task', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')")
        .bind(issue).bind(workspace).execute(pool).await.unwrap();
    Owners {
        workspace,
        milestone,
        issue,
    }
}

/// A single-file artifact as it was written before 0030, with its bytes on disk.
async fn legacy_file(
    pool: &SqlitePool,
    directory: &path::Path,
    owner: (Uuid, Option<Uuid>, Option<Uuid>),
    filename: &str,
    bytes: &[u8],
) -> Uuid {
    let (workspace, issue, milestone) = owner;
    let id = Uuid::now_v7();
    sqlx::query("insert into artifacts (id, workspace_id, milestone_id, issue_id, title, kind, filename, mime, size, sha256, created_at) values (?,?,?,?,?,'archive',?,'application/zip',?,'abc','2026-01-01T00:00:00Z')")
        .bind(id).bind(workspace).bind(milestone).bind(issue).bind(filename)
        .bind(filename).bind(bytes.len() as i64)
        .execute(pool).await.unwrap();
    let on_disk = directory.join("artifacts").join(id.to_string());
    fs::create_dir_all(&on_disk).unwrap();
    fs::write(on_disk.join(filename), bytes).unwrap();
    id
}

async fn columns(db: &Db) -> Vec<String> {
    sqlx::query_scalar("select name from pragma_table_info('artifacts')")
        .fetch_all(&db.pool)
        .await
        .unwrap()
}

/// What `/artifacts/<id>` serves: the bytes of the `artifact_files` row with that id.
async fn served(db: &Db, id: Uuid) -> Vec<u8> {
    let artifacts = ArtifactService::new(db);
    let file = artifacts.file(id).await.unwrap();
    fs::read(artifacts.file_path(&file)).unwrap()
}

#[tokio::test]
async fn files_from_before_0030_survive_the_dropped_columns() {
    let directory = env::temp_dir().join(format!("hulahoop-0049-{}", Uuid::now_v7()));
    let pool = before_documents(&directory).await;
    let Owners {
        workspace,
        milestone,
        issue,
    } = owners(&pool).await;
    let prototype = legacy_file(
        &pool,
        &directory,
        (workspace, None, Some(milestone)),
        "Hulahoop 0.1.0.zip",
        b"prototype zip",
    )
    .await;
    let attached = legacy_file(
        &pool,
        &directory,
        (workspace, Some(issue), None),
        "spec.md",
        b"# Spec",
    )
    .await;
    pool.close().await;

    let db = Db::open(&directory).await.expect("0030 to 0049 apply");

    let artifacts = ArtifactService::new(&db);
    for (id, filename, bytes) in [
        (prototype, "Hulahoop 0.1.0.zip", &b"prototype zip"[..]),
        (attached, "spec.md", &b"# Spec"[..]),
    ] {
        assert!(artifacts.get(id).await.is_ok(), "{filename} still loads");
        let files = artifacts.files(id).await.unwrap();
        assert_eq!(files.len(), 1, "{filename} lists its one file");
        assert_eq!(files[0].id, id, "the file keeps its artifact's id");
        assert_eq!(files[0].filename, filename);
        assert_eq!(served(&db, id).await, bytes, "{filename} downloads");
    }

    let left = columns(&db).await;
    for dropped in DROPPED {
        assert!(
            !left.contains(&dropped.to_string()),
            "{dropped} is still on artifacts: {left:?}"
        );
    }

    let task_files = serde_json::to_value(artifacts.files_of_issue(issue).await.unwrap()).unwrap();
    let only: &Value = &task_files[0];
    assert_eq!(task_files.as_array().map(Vec::len), Some(1));
    assert_eq!(only["id"], attached.to_string());
    assert_eq!(only["artifact_id"], attached.to_string());
    assert_eq!(only["filename"], "spec.md");
    assert_eq!(only["whole"], true, "the file is all its artifact holds");
    assert_eq!(artifacts.count_files_of_issue(issue).await.unwrap(), 1);

    db.pool.close().await;
    let _ = fs::remove_dir_all(directory);
}

/// A row that held its file only on itself, with no `artifact_files` row, is
/// copied over before the columns go.
#[tokio::test]
async fn a_file_held_only_on_its_row_is_copied_before_the_drop() {
    let directory = env::temp_dir().join(format!("hulahoop-0049-orphan-{}", Uuid::now_v7()));
    let pool = before_documents(&directory).await;
    let Owners { workspace, .. } = owners(&pool).await;
    let mut to_0048 = sqlx::migrate!("./migrations");
    to_0048.migrations = to_0048
        .migrations
        .iter()
        .filter(|migration| migration.version < 49)
        .cloned()
        .collect::<Vec<_>>()
        .into();
    to_0048.run(&pool).await.unwrap();
    let orphan = legacy_file(
        &pool,
        &directory,
        (workspace, None, None),
        "notes.txt",
        b"notes",
    )
    .await;
    sqlx::query("delete from artifact_files where artifact_id = ?")
        .bind(orphan)
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;

    let db = Db::open(&directory).await.expect("0049 applies");

    let applied: Option<i64> =
        sqlx::query_scalar("select version from _sqlx_migrations where version = 49 and success")
            .fetch_optional(&db.pool)
            .await
            .unwrap();
    assert_eq!(applied, Some(49), "migration 0049 ran");
    assert_eq!(served(&db, orphan).await, b"notes");
    db.pool.close().await;
    let _ = fs::remove_dir_all(directory);
}

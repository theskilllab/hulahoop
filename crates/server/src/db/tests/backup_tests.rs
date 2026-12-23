use super::*;
use crate::changes::Changes;
use sqlx::migrate::Migrator;
use sqlx::sqlite::SqliteJournalMode;
use std::borrow::Cow;
use std::{env, fs};

fn scratch(name: &str) -> PathBuf {
    let dir = env::temp_dir().join(format!("hulahoop-{name}-{}", uuid::Uuid::now_v7()));
    fs::create_dir_all(&dir).expect("temp dir");
    dir
}

#[test]
fn a_copy_is_taken_before_the_database_is_opened() {
    let dir = scratch("backup");
    let file = dir.join("hulahoop.sqlite");
    fs::write(&file, b"rows").expect("write");
    backup_before_migrations(&file, &dir);
    let copies: Vec<_> = fs::read_dir(dir.join("backups"))
        .expect("backups")
        .filter_map(|entry| entry.ok())
        .collect();
    assert_eq!(copies.len(), 1, "one copy per start");
    assert_eq!(
        copies[0].path().extension().and_then(|ext| ext.to_str()),
        Some("sqlite")
    );
    assert_eq!(fs::read(copies[0].path()).expect("read"), b"rows");
    fs::remove_dir_all(&dir).expect("cleanup");
}

#[test]
fn a_first_start_has_nothing_to_copy() {
    let dir = scratch("first");
    backup_before_migrations(&dir.join("hulahoop.sqlite"), &dir);
    assert!(!dir.join("backups").exists());
    fs::remove_dir_all(&dir).expect("cleanup");
}

#[test]
fn only_the_newest_copies_are_kept() {
    let dir = scratch("prune");
    let backups = dir.join("backups");
    fs::create_dir_all(&backups).expect("backups");
    for day in 0..8 {
        fs::write(
            backups.join(format!("hulahoop-2026010{day}-000000.sqlite")),
            b"x",
        )
        .expect("write");
    }
    prune_backups(&backups, 5);
    assert_eq!(fs::read_dir(&backups).expect("list").count(), 5);
    assert!(backups.join("hulahoop-20260107-000000.sqlite").exists());
    assert!(!backups.join("hulahoop-20260100-000000.sqlite").exists());
    fs::remove_dir_all(&dir).expect("cleanup");
}

/// 0023 rebuilds `issues` and `runs`, which have children. Applied to a
/// database that already holds a task with runs and comments, it used to
/// fail with `FOREIGN KEY constraint failed`, because sqlx runs it inside a
/// transaction where `PRAGMA foreign_keys = OFF` does nothing.
#[tokio::test]
async fn rebuilding_a_parent_table_keeps_its_children() {
    let dir = scratch("rebuild");
    let file = contract::database_file(&dir);
    let options = SqliteConnectOptions::from_str(&format!("sqlite://{}", file.display()))
        .expect("options")
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .foreign_keys(true);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .expect("pool");
    let full = migrations();
    let before = Migrator {
        migrations: Cow::Owned(
            full.iter()
                .filter(|migration| migration.version < 23)
                .cloned()
                .collect(),
        ),
        ..full
    };
    before.run(&pool).await.expect("migrations before 0023");
    let db = Db {
        orm: SqlxSqliteConnector::from_sqlx_sqlite_pool(pool.clone()),
        pool,
        data_dir: dir.clone(),
        changes: Changes::detached(),
    };
    let workspace = db.seed_local().await.expect("seed");
    let (project, repo, agent, issue, run, comment) = (
        uuid::Uuid::now_v7(),
        uuid::Uuid::now_v7(),
        uuid::Uuid::now_v7(),
        uuid::Uuid::now_v7(),
        uuid::Uuid::now_v7(),
        uuid::Uuid::now_v7(),
    );
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?, 'Keep',?)")
        .bind(project)
        .bind(workspace)
        .bind(&now)
        .execute(&db.pool)
        .await
        .expect("project");
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?, 'repo','/tmp/repo','1',?)")
            .bind(repo).bind(project).bind(&now).execute(&db.pool).await.expect("repo");
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?, 'builder','pi','model-x',?,?)")
            .bind(agent).bind(workspace).bind(&now).bind(&now).execute(&db.pool).await.expect("agent");
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,?,?, 'KEP-1',1,'Task','done',?,?)")
            .bind(issue).bind(workspace).bind(project).bind(repo).bind(&now).bind(&now).execute(&db.pool).await.expect("issue");
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,?,1,'main','prompt','/tmp','succeeded','model-x',?)")
            .bind(run).bind(issue).bind(repo).bind(agent).bind(&now).execute(&db.pool).await.expect("run");
    sqlx::query("insert into comments (id, issue_id, author_type, body, created_at, run_id) values (?,?, 'agent','done',?,?)")
            .bind(comment).bind(issue).bind(&now).bind(run).execute(&db.pool).await.expect("comment");
    db.pool.close().await;

    let db = Db::open(&dir)
        .await
        .expect("0023 applies over existing rows");
    let counts: (i64, i64, i64) = sqlx::query_as(
            "select (select count(*) from issues), (select count(*) from runs), (select count(*) from comments)",
        )
        .fetch_one(&db.pool)
        .await
        .expect("counts");
    assert_eq!(
        counts,
        (1, 1, 1),
        "the task, its run and its comment survive"
    );
    sqlx::query("update issues set repo_id = null where id = ?")
        .bind(issue)
        .execute(&db.pool)
        .await
        .expect("repo_id is optional after 0023");
    let enforced: (i64,) = sqlx::query_as("pragma foreign_keys")
        .fetch_one(&db.pool)
        .await
        .expect("pragma");
    assert_eq!(enforced.0, 1, "the pool still enforces foreign keys");
    db.pool.close().await;
    fs::remove_dir_all(&dir).expect("cleanup");
}

/// 0030 turns single-file artifacts into documents that own files. Applied
/// over a row written before it, the row keeps its id, becomes type `file`
/// and gets its file attached, still at the same path on disk.
#[tokio::test]
async fn an_artifact_from_before_0030_keeps_its_file() {
    let dir = scratch("artifact-docs");
    let file = contract::database_file(&dir);
    let options = SqliteConnectOptions::from_str(&format!("sqlite://{}", file.display()))
        .expect("options")
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .foreign_keys(true);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .expect("pool");
    let full = migrations();
    let before = Migrator {
        migrations: Cow::Owned(
            full.iter()
                .filter(|migration| migration.version < 30)
                .cloned()
                .collect(),
        ),
        ..full
    };
    before.run(&pool).await.expect("migrations before 0030");
    let db = Db {
        orm: SqlxSqliteConnector::from_sqlx_sqlite_pool(pool.clone()),
        pool,
        data_dir: dir.clone(),
        changes: Changes::detached(),
    };
    let workspace = db.seed_local().await.expect("seed");
    let id = uuid::Uuid::now_v7();
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query("insert into artifacts (id, workspace_id, title, filename, mime, size, sha256, created_at) values (?,?, 'Old spec','spec.md','text/markdown',6,'abc',?)")
            .bind(id).bind(workspace).bind(&now).execute(&db.pool).await.expect("artifact");
    let on_disk = dir.join("artifacts").join(id.to_string());
    fs::create_dir_all(&on_disk).expect("artifact dir");
    fs::write(on_disk.join("spec.md"), b"# Spec").expect("artifact bytes");
    db.pool.close().await;

    let db = Db::open(&dir)
        .await
        .expect("0030 applies over existing rows");
    let row: (String, String, String) =
        sqlx::query_as("select artifact_type, content, updated_at from artifacts where id = ?")
            .bind(id)
            .fetch_one(&db.pool)
            .await
            .expect("row");
    assert_eq!(row, ("file".into(), String::new(), now));
    let attached: Vec<(uuid::Uuid, String, i64)> =
        sqlx::query_as("select id, filename, size from artifact_files where artifact_id = ?")
            .bind(id)
            .fetch_all(&db.pool)
            .await
            .expect("files");
    assert_eq!(attached, vec![(id, "spec.md".to_string(), 6)]);
    assert!(on_disk.join("spec.md").exists());
    db.pool.close().await;
    fs::remove_dir_all(&dir).expect("cleanup");
}

/// 0041 retires the text markers. Saved notes that tell agents how to
/// write one are archived (kept, not deleted); other notes stay live. The
/// one seeded skill phrase that names a marker is reworded.
#[tokio::test]
async fn notes_that_name_a_marker_are_archived_by_0041() {
    let dir = scratch("markers-removed");
    let file = contract::database_file(&dir);
    let options = SqliteConnectOptions::from_str(&format!("sqlite://{}", file.display()))
        .expect("options")
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .foreign_keys(true);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .expect("pool");
    let full = migrations();
    let before = Migrator {
        migrations: Cow::Owned(
            full.iter()
                .filter(|migration| migration.version < 41)
                .cloned()
                .collect(),
        ),
        ..full
    };
    before.run(&pool).await.expect("migrations before 0041");
    let db = Db {
        orm: SqlxSqliteConnector::from_sqlx_sqlite_pool(pool.clone()),
        pool,
        data_dir: dir.clone(),
        changes: Changes::detached(),
    };
    let workspace = db.seed_local().await.expect("seed");
    let now = chrono::Utc::now().to_rfc3339();
    let notes = [
            ("Runner tests need a JSON adapter line", "A test whose closing message carries a verdict marker must end with `HULAHOOP_VERDICT: done`."),
            ("HULAHOOP_QUESTION blocks the task", "Ask a person with it."),
            ("Commit subjects", "Name the commit with HULAHOOP_COMMIT: <title>."),
            ("Saving notes", "Write HULAHOOP_MEMORY: workspace fact title — body."),
            ("Install jj first", "The mirror needs jj before the first run."),
        ];
    for (title, body) in notes {
        sqlx::query("insert into memories (id, workspace_id, scope, scope_ref, kind, title, body, created_at, updated_at) values (?,?, 'workspace','', 'gotcha',?,?,?,?)")
                .bind(uuid::Uuid::now_v7()).bind(workspace).bind(title).bind(body).bind(&now).bind(&now)
                .execute(&db.pool).await.expect("note");
    }
    let skill =
        "Follow `run-contract` for validation, handover, and the final verdict or question marker.";
    sqlx::query("insert into skills (id, workspace_id, name, description, source, created_at, updated_at) values (?,?, 'hulahoop-context','', ?,?,?)")
            .bind(uuid::Uuid::now_v7()).bind(workspace).bind(skill).bind(&now).bind(&now)
            .execute(&db.pool).await.expect("skill");
    db.pool.close().await;

    let db = Db::open(&dir)
        .await
        .expect("0041 applies over existing rows");
    let live: Vec<String> =
        sqlx::query_scalar("select title from memories where archived_at is null order by title")
            .fetch_all(&db.pool)
            .await
            .expect("live notes");
    assert_eq!(live, ["Install jj first"]);
    let archived: i64 =
        sqlx::query_scalar("select count(*) from memories where archived_at is not null")
            .fetch_one(&db.pool)
            .await
            .expect("archived notes");
    assert_eq!(archived, 4, "archived, not deleted");
    let source: String =
        sqlx::query_scalar("select source from skills where name = 'hulahoop-context'")
            .fetch_one(&db.pool)
            .await
            .expect("skill");
    assert_eq!(
        source,
        "Follow `run-contract` for validation, handover, and how the turn ends."
    );
    db.pool.close().await;
    fs::remove_dir_all(&dir).expect("cleanup");
}

//! The migration named `id columns uuid text` redeclares every column that
//! holds a 16-byte id as `uuid_text` by editing the stored schema text, so
//! `sea-orm-cli` types it `Uuid`. No row may change. These tests are about
//! migrating, so they run the migrator by hand.

use super::migrations;
use sqlx::migrate::Migrator;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{AssertSqlSafe, SqlitePool};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::{env, fs};
use uuid::Uuid;

/// The migration is found by its description, so its number is written once,
/// in its file name.
const DESCRIPTION: &str = "id columns uuid text";

/// Every column that holds a 16-byte id. Written out rather than derived by
/// the migration's guard rule, so that the test and the guard check each other.
const ID_COLUMNS: [(&str, &str); 164] = [
    ("agent_preflight", "agent_id"),
    ("agent_preflight", "repo_id"),
    ("agents", "id"),
    ("agents", "workspace_id"),
    ("agent_skills", "agent_id"),
    ("agent_skills", "skill_id"),
    ("api_tokens", "id"),
    ("api_tokens", "user_id"),
    ("approvals", "id"),
    ("approvals", "issue_id"),
    ("approvals", "run_id"),
    ("approvals", "approved_by"),
    ("artifact_files", "id"),
    ("artifact_files", "artifact_id"),
    ("artifacts", "id"),
    ("artifacts", "workspace_id"),
    ("artifacts", "project_id"),
    ("artifacts", "milestone_id"),
    ("artifacts", "issue_id"),
    ("checkouts", "id"),
    ("checkouts", "project_id"),
    ("checkouts", "repo_id"),
    ("checkouts", "owner_id"),
    ("comments", "id"),
    ("comments", "issue_id"),
    ("comments", "run_id"),
    ("comments", "answers_comment_id"),
    ("comments", "replies_to_comment_id"),
    ("connectors", "id"),
    ("cost_plans", "workspace_id"),
    ("cost_settings", "workspace_id"),
    ("decisions", "id"),
    ("decisions", "run_id"),
    ("decisions", "issue_id"),
    ("invites", "created_by"),
    ("issue_events", "id"),
    ("issue_events", "issue_id"),
    ("issue_events", "actor_id"),
    ("issue_links", "issue_id"),
    ("issue_links", "linked_id"),
    ("issue_repo_choices", "issue_id"),
    ("issue_repo_choices", "repo_id"),
    ("issue_repo_choices", "run_id"),
    ("issue_repo_choices", "agent_id"),
    ("issues", "id"),
    ("issues", "workspace_id"),
    ("issues", "project_id"),
    ("issues", "repo_id"),
    ("issues", "milestone_id"),
    ("issues", "pinned_comment_id"),
    ("issues", "current_run_id"),
    ("issues", "onboards_repo_id"),
    ("issues", "lumi_question_id"),
    ("lumi_messages", "id"),
    ("lumi_messages", "workspace_id"),
    ("lumi_messages", "job_id"),
    ("lumi_messages", "asked_by"),
    ("lumi_messages", "answer_job_id"),
    ("lumi_messages", "routine_id"),
    ("mcp_calls", "id"),
    ("mcp_calls", "workspace_id"),
    ("mcp_calls", "run_id"),
    ("mcp_calls", "issue_id"),
    ("mcp_calls", "user_id"),
    ("mcp_calls", "lumi_job_id"),
    ("mcp_calls", "artifact_id"),
    ("memories", "id"),
    ("memories", "workspace_id"),
    ("memories", "source_issue_id"),
    ("memories", "source_run_id"),
    ("memories", "source_comment_id"),
    ("memories", "replaced_by"),
    ("memories", "private_to"),
    ("milestones", "id"),
    ("milestones", "workspace_id"),
    ("milestones", "project_id"),
    ("personal_tokens", "user_id"),
    ("projects", "id"),
    ("projects", "workspace_id"),
    ("pull_request_comments", "id"),
    ("pull_request_comments", "repo_id"),
    ("pull_request_repos", "repo_id"),
    ("pull_requests", "repo_id"),
    ("release_left_out", "release_id"),
    ("release_left_out", "issue_id"),
    ("releases", "id"),
    ("releases", "workspace_id"),
    ("releases", "milestone_id"),
    ("releases", "repo_id"),
    ("releases", "created_by"),
    ("releases", "published_by"),
    ("release_writings", "id"),
    ("release_writings", "workspace_id"),
    ("release_writings", "repo_id"),
    ("release_writings", "job_id"),
    ("release_writings", "asked_by"),
    ("repo_commits", "repo_id"),
    ("repo_locks", "repo_id"),
    ("repo_recordings", "repo_id"),
    ("repo_recordings", "user_id"),
    ("repo_recordings", "run_id"),
    ("repos", "id"),
    ("repos", "project_id"),
    ("repo_tags", "repo_id"),
    ("repo_tool_folders", "id"),
    ("repo_tool_folders", "repo_id"),
    ("repo_tool_folders", "asked_by_run"),
    ("repo_tool_folders", "decided_by"),
    ("repo_tool_folders", "asked_in_issue"),
    ("reviews", "id"),
    ("reviews", "issue_id"),
    ("reviews", "reviewed_run_id"),
    ("reviews", "reviewer_run_id"),
    ("routine_firings", "id"),
    ("routine_firings", "routine_id"),
    ("routine_firings", "workspace_id"),
    ("routine_firings", "job_id"),
    ("routine_firings", "message_id"),
    ("routines", "id"),
    ("routines", "workspace_id"),
    ("routines", "created_by"),
    ("routines", "created_job_id"),
    ("run_events", "id"),
    ("run_events", "run_id"),
    ("runner_jobs", "id"),
    ("runner_jobs", "repo_id"),
    ("runner_jobs", "issue_id"),
    ("run_readings", "run_id"),
    ("run_remedies", "run_id"),
    ("run_remedies", "issue_id"),
    ("run_remedies", "decision_id"),
    ("run_remedies", "next_run_id"),
    ("runs", "id"),
    ("runs", "issue_id"),
    ("runs", "repo_id"),
    ("runs", "agent_id"),
    ("runs", "parent_run_id"),
    ("runs", "reply_to_comment_id"),
    ("run_turn_results", "run_id"),
    ("run_turn_results", "repo_id"),
    ("run_turn_results", "return_to"),
    ("sessions", "user_id"),
    ("skills", "id"),
    ("skills", "workspace_id"),
    ("split_proposals", "id"),
    ("split_proposals", "workspace_id"),
    ("split_proposals", "issue_id"),
    ("split_proposals", "run_id"),
    ("split_proposals", "agent_id"),
    ("split_proposals", "comment_id"),
    ("split_proposals", "decided_by"),
    ("task_proposals", "id"),
    ("task_proposals", "workspace_id"),
    ("task_proposals", "project_id"),
    ("task_proposals", "issue_id"),
    ("task_proposals", "run_id"),
    ("task_proposals", "agent_id"),
    ("task_proposals", "task_id"),
    ("task_proposals", "decided_by"),
    ("users", "id"),
    ("workflows", "workspace_id"),
    ("workspace_members", "workspace_id"),
    ("workspace_members", "user_id"),
    ("workspaces", "id"),
];

/// Columns named like an id that hold text or a number; they stay as declared.
const STAY: [(&str, &str); 8] = [
    ("comments", "author_id"),
    ("issues", "assignee_id"),
    ("runs", "runner_id"),
    ("runs", "connector_id"),
    ("cost_plans", "connector_id"),
    ("releases", "github_release_id"),
    ("repo_recordings", "set_by"),
    ("memories", "scope_ref"),
];

/// Names that mark an id column besides `id` and `*_id`.
const EXTRA_NAMES: [&str; 10] = [
    "asked_by",
    "created_by",
    "decided_by",
    "published_by",
    "approved_by",
    "replaced_by",
    "return_to",
    "asked_by_run",
    "private_to",
    "asked_in_issue",
];

/// Values for the columns under a `check` constraint.
const CHECKED: [(&str, &str, &str); 8] = [
    ("memories", "scope", "workspace"),
    ("memories", "kind", "fact"),
    ("repo_tool_folders", "state", "pending"),
    ("repo_recordings", "field", "setup"),
    ("repo_recordings", "set_by", "person"),
    ("issue_links", "kind", "part_of"),
    ("split_proposals", "state", "open"),
    ("task_proposals", "state", "open"),
];

/// Every id column of the first seeded row holds K1 and of the second K2, so
/// every foreign key finds its parent.
const KEYS: [Uuid; 2] = [Uuid::from_bytes([0x11; 16]), Uuid::from_bytes([0x22; 16])];

/// `pragma_table_xinfo` of one column apart from its name: cid, declared type
/// (lower case), not null, default, primary key position, hidden.
type ColumnInfo = (i64, String, i64, Option<String>, i64, i64);

/// A `pragma_table_xinfo` row as read: the column's name, then its `ColumnInfo`.
type XinfoRow = (String, i64, String, i64, Option<String>, i64, i64);

/// Everything the migration must leave alone, read before and after it.
struct Snapshot {
    rows: BTreeMap<String, Vec<String>>,
    objects: Vec<(String, String, String, i64, Option<String>)>,
    columns: BTreeMap<(String, String), ColumnInfo>,
}

enum Value {
    Id(Uuid),
    Text(String),
    Int(i64),
    Blob(Vec<u8>),
}

fn listed(list: &[(&str, &str)], table: &str, column: &str) -> bool {
    list.iter().any(|(t, c)| *t == table && *c == column)
}

fn affected_tables() -> BTreeSet<&'static str> {
    ID_COLUMNS.iter().map(|(table, _)| *table).collect()
}

fn new_version() -> i64 {
    migrations()
        .iter()
        .find(|migration| migration.description == DESCRIPTION)
        .map(|migration| migration.version)
        .unwrap_or_else(|| panic!("no migration described `{DESCRIPTION}`"))
}

fn migrator(keep: impl Fn(i64) -> bool) -> Migrator {
    let full = migrations();
    Migrator {
        migrations: Cow::Owned(
            full.iter()
                .filter(|migration| keep(migration.version))
                .cloned()
                .collect(),
        ),
        ..full
    }
}

fn scratch() -> PathBuf {
    let dir = env::temp_dir().join(format!("hulahoop-uuid-text-{}", Uuid::now_v7()));
    fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

/// A file, not `:memory:`, because a second connection has to see it.
async fn connect(file: &Path) -> SqlitePool {
    let options = SqliteConnectOptions::from_str(&format!("sqlite://{}", file.display()))
        .expect("options")
        .create_if_missing(true)
        .foreign_keys(false);
    SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .expect("pool")
}

async fn declared(pool: &SqlitePool, table: &str, column: &str) -> String {
    sqlx::query_scalar("select lower(type) from pragma_table_info(?) where name = ?")
        .bind(table)
        .bind(column)
        .fetch_one(pool)
        .await
        .unwrap_or_else(|error| panic!("{table}.{column}: {error}"))
}

fn value(table: &str, column: &str, kind: &str, row: usize) -> Value {
    if listed(&ID_COLUMNS, table, column) {
        return Value::Id(KEYS[row]);
    }
    if let Some((_, _, fixed)) = CHECKED.iter().find(|(t, c, _)| *t == table && *c == column) {
        return Value::Text(fixed.to_string());
    }
    match kind {
        "integer" | "real" => Value::Int(row as i64 + 1),
        "blob" => Value::Blob(vec![row as u8 + 1, 0xab]),
        _ => Value::Text(format!("{column}-{}", row + 1)),
    }
}

/// Two rows in `table`, every column filled. Only identifiers read from the
/// schema are spliced into the statement; every value is bound.
async fn seed(pool: &SqlitePool, table: &str) {
    let columns: Vec<(String, String)> =
        sqlx::query_as("select name, lower(type) from pragma_table_info(?) order by cid")
            .bind(table)
            .fetch_all(pool)
            .await
            .expect("columns");
    let names: Vec<String> = columns
        .iter()
        .map(|(name, _)| format!("\"{name}\""))
        .collect();
    let marks = vec!["?"; columns.len()].join(", ");
    let sql = format!(
        "insert into \"{table}\" ({}) values ({marks})",
        names.join(", ")
    );
    for row in 0..2 {
        let mut query = sqlx::query(AssertSqlSafe(sql.clone()));
        for (name, kind) in &columns {
            query = match value(table, name, kind, row) {
                Value::Id(id) => query.bind(id),
                Value::Text(text) => query.bind(text),
                Value::Int(number) => query.bind(number),
                Value::Blob(bytes) => query.bind(bytes),
            };
        }
        query
            .execute(pool)
            .await
            .unwrap_or_else(|error| panic!("seed {table}: {error}"));
    }
}

async fn every_table(pool: &SqlitePool) -> Vec<String> {
    sqlx::query_scalar(
        "select name from sqlite_schema where type = 'table'
           and name not like 'sqlite\\_%' escape '\\' and name <> '_sqlx_migrations'
         order by name",
    )
    .fetch_all(pool)
    .await
    .expect("tables")
}

/// Every row of `table` as `typeof:hex` of each column, sorted, so a value
/// whose bytes or storage class changed shows.
async fn rows_of(pool: &SqlitePool, table: &str) -> Vec<String> {
    let names: Vec<String> = sqlx::query_scalar("select name from pragma_table_info(?)")
        .bind(table)
        .fetch_all(pool)
        .await
        .expect("names");
    let cells: Vec<String> = names
        .iter()
        .map(|name| format!("typeof(\"{name}\") || ':' || hex(\"{name}\")"))
        .collect();
    let sql = format!("select {} from \"{table}\"", cells.join(" || '|' || "));
    let mut rows: Vec<String> = sqlx::query_scalar(AssertSqlSafe(sql))
        .fetch_all(pool)
        .await
        .unwrap_or_else(|error| panic!("rows of {table}: {error}"));
    rows.sort();
    rows
}

async fn columns_of(pool: &SqlitePool, table: &str) -> Vec<(String, ColumnInfo)> {
    let rows: Vec<XinfoRow> = sqlx::query_as(
        "select name, cid, lower(type), \"notnull\", dflt_value, pk, hidden
           from pragma_table_xinfo(?)",
    )
    .bind(table)
    .fetch_all(pool)
    .await
    .expect("xinfo");
    rows.into_iter()
        .map(|(name, cid, kind, notnull, default, pk, hidden)| {
            (name, (cid, kind, notnull, default, pk, hidden))
        })
        .collect()
}

async fn snapshot(pool: &SqlitePool) -> Snapshot {
    let mut rows = BTreeMap::new();
    let mut columns = BTreeMap::new();
    for table in every_table(pool).await {
        rows.insert(table.clone(), rows_of(pool, &table).await);
        for (name, info) in columns_of(pool, &table).await {
            columns.insert((table.clone(), name), info);
        }
    }
    let objects = sqlx::query_as(
        "select type, name, tbl_name, rootpage, sql from sqlite_schema
          where type in ('index', 'trigger') order by type, name",
    )
    .fetch_all(pool)
    .await
    .expect("indexes and triggers");
    Snapshot {
        rows,
        objects,
        columns,
    }
}

/// Listed columns go from `text` or `blob` to `uuid_text`; every other part
/// of every column stays as it was.
fn assert_declarations(before: &Snapshot, after: &Snapshot) {
    let names = |s: &Snapshot| s.columns.keys().cloned().collect::<Vec<_>>();
    assert_eq!(names(before), names(after), "the same tables and columns");
    for ((table, column), old) in &before.columns {
        let new = &after.columns[&(table.clone(), column.clone())];
        if listed(&ID_COLUMNS, table, column) {
            assert!(
                old.1 == "text" || old.1 == "blob",
                "{table}.{column} was declared {} before",
                old.1
            );
            assert_eq!(new.1, "uuid_text", "{table}.{column} after");
            let (mut old, mut new) = (old.clone(), new.clone());
            old.1.clear();
            new.1.clear();
            assert_eq!(old, new, "{table}.{column} apart from its type");
        } else {
            assert_eq!(old, new, "{table}.{column} is untouched");
        }
    }
    for (table, column) in STAY {
        let key = (table.to_string(), column.to_string());
        assert_eq!(
            before.columns[&key].1, after.columns[&key].1,
            "{table}.{column} stays"
        );
        assert_ne!(
            after.columns[&key].1, "uuid_text",
            "{table}.{column} is not an id"
        );
    }
}

async fn assert_clean(pool: &SqlitePool) {
    let integrity: Vec<String> = sqlx::query_scalar("pragma integrity_check")
        .fetch_all(pool)
        .await
        .expect("integrity_check");
    assert_eq!(integrity, vec!["ok".to_string()]);
    let broken = sqlx::query("pragma foreign_key_check")
        .fetch_all(pool)
        .await
        .expect("foreign_key_check");
    assert!(broken.is_empty(), "{} broken foreign keys", broken.len());
}

/// A lookup bound with a `Uuid` finds its row in every table, whatever the
/// column's affinity is now.
async fn assert_lookups(pool: &SqlitePool) {
    for table in affected_tables() {
        let (_, column) = ID_COLUMNS
            .iter()
            .find(|(t, _)| *t == table)
            .expect("listed");
        let sql = format!("select count(*) from \"{table}\" where \"{column}\" = ?");
        let found: i64 = sqlx::query_scalar(AssertSqlSafe(sql))
            .bind(KEYS[0])
            .fetch_one(pool)
            .await
            .unwrap_or_else(|error| panic!("lookup in {table}: {error}"));
        assert!(found >= 1, "{table}.{column} = K1 finds no row");
    }
}

async fn assert_a_note_is_found(pool: &SqlitePool) {
    sqlx::query("pragma foreign_keys = on")
        .execute(pool)
        .await
        .expect("foreign keys on");
    let id = Uuid::now_v7();
    sqlx::query(
        "insert into memories (id, workspace_id, scope, kind, title, body, created_at, updated_at)
         values (?, ?, 'workspace', 'fact', 'Quokkas nap at noon', 'A made-up note.', 'now', 'now')",
    )
    .bind(id)
    .bind(KEYS[0])
    .execute(pool)
    .await
    .expect("a new memory");
    let found: Uuid = sqlx::query_scalar(
        "select m.id from memories_fts f join memories m on m.rowid = f.rowid
          where memories_fts match 'quokkas'",
    )
    .fetch_one(pool)
    .await
    .expect("found through memories_fts");
    assert_eq!(found, id);
}

#[tokio::test]
async fn rows_indexes_and_triggers_survive() {
    let version = new_version();
    let dir = scratch();
    let file = dir.join("hulahoop.sqlite");
    let pool = connect(&file).await;
    migrator(|v| v < version)
        .run(&pool)
        .await
        .expect("migrations before");
    for table in affected_tables() {
        seed(&pool, table).await;
    }
    let other = connect(&file).await;
    assert_eq!(declared(&other, "users", "id").await, "text");
    let before = snapshot(&pool).await;
    for table in affected_tables() {
        assert!(before.rows[table].len() >= 2, "{table} is seeded");
    }

    migrator(|v| v <= version)
        .run(&pool)
        .await
        .expect("the migration");

    let after = snapshot(&pool).await;
    assert_eq!(before.rows, after.rows, "every row byte for byte");
    assert_eq!(before.objects, after.objects, "indexes and triggers");
    assert_declarations(&before, &after);
    assert_clean(&pool).await;
    assert_lookups(&pool).await;
    assert_eq!(
        declared(&other, "users", "id").await,
        "uuid_text",
        "a connection opened before the migration"
    );
    assert_a_note_is_found(&pool).await;
    pool.close().await;
    other.close().await;
    fs::remove_dir_all(&dir).expect("cleanup");
}

#[tokio::test]
async fn a_missed_id_column_fails_the_migration() {
    let version = new_version();
    let dir = scratch();
    let file = dir.join("hulahoop.sqlite");
    let pool = connect(&file).await;
    migrator(|v| v < version)
        .run(&pool)
        .await
        .expect("migrations before");
    sqlx::query("alter table users add column extra_id text")
        .execute(&pool)
        .await
        .expect("a missed id column");

    let outcome = migrator(|v| v <= version).run(&pool).await;

    assert!(outcome.is_err(), "the guard refuses a missed id column");
    assert_eq!(declared(&pool, "users", "id").await, "text");
    let other = connect(&file).await;
    assert_eq!(declared(&other, "users", "id").await, "text", "on disk too");
    let guard: i64 =
        sqlx::query_scalar("select count(*) from sqlite_schema where name = 'redeclare_guard'")
            .fetch_one(&pool)
            .await
            .expect("guard");
    assert_eq!(guard, 0, "no guard table is left");
    let applied: i64 =
        sqlx::query_scalar("select count(*) from _sqlx_migrations where version = ?")
            .bind(version)
            .fetch_one(&pool)
            .await
            .expect("applied");
    assert_eq!(applied, 0, "the migration is not recorded");
    pool.close().await;
    other.close().await;
    fs::remove_dir_all(&dir).expect("cleanup");
}

fn id_named(column: &str) -> bool {
    column == "id" || column.ends_with("_id") || EXTRA_NAMES.contains(&column)
}

#[tokio::test]
async fn a_new_database_declares_every_id_uuid_text() {
    let options = SqliteConnectOptions::from_str("sqlite::memory:").expect("options");
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .expect("pool");
    migrations().run(&pool).await.expect("every migration");

    let mut wrong = Vec::new();
    for (table, column) in ID_COLUMNS {
        let kind = declared(&pool, table, column).await;
        if kind != "uuid_text" {
            wrong.push(format!("{table}.{column} {kind}"));
        }
    }
    assert_eq!(wrong, Vec::<String>::new(), "listed columns not uuid_text");

    let columns: Vec<(String, String, String)> = sqlx::query_as(
        "select s.name, c.name, lower(c.type)
           from sqlite_schema s join pragma_table_info(s.name) c
          where s.type = 'table'
            and s.name not like 'sqlite\\_%' escape '\\'
            and s.name not like '\\_sqlx\\_%' escape '\\'
            and s.name not like 'memories\\_fts%' escape '\\'",
    )
    .fetch_all(&pool)
    .await
    .expect("columns");
    let left: Vec<String> = columns
        .into_iter()
        .filter(|(table, column, kind)| {
            id_named(column) && (kind == "text" || kind == "blob") && !listed(&STAY, table, column)
        })
        .map(|(table, column, kind)| format!("{table}.{column} {kind}"))
        .collect();
    assert_eq!(left, Vec::<String>::new(), "id columns still text or blob");
}

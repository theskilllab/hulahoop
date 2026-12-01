//! What changed in the database, announced to whoever is watching a workspace.
//!
//! Every write goes through this process, and every pooled connection carries
//! SQLite's own hooks, so no write path can forget to announce itself: the
//! update hook notes each row a transaction touches, the commit hook hands the
//! notes over, and the rollback hook throws them away. A hook cannot run SQL and
//! must stay cheap, so it copies a table name and a rowid and nothing more. A
//! task then reads which workspace, task and run each row belongs to and
//! publishes one event per workspace for a burst of writes.
//!
//! An event names tables and ids, never content. A client still reads
//! everything through its normal, permission-checked queries.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sqlx::sqlite::{LockedSqliteHandle, SqliteOperation, SqliteRow};
use sqlx::{Row, SqlitePool};
use tokio::sync::{broadcast, mpsc};
use uuid::Uuid;

/// How long writes are gathered into one event. A turn that finishes writes a
/// dozen rows in a few milliseconds; a watcher should reload once.
pub const COALESCE: Duration = Duration::from_millis(300);

/// How long after a commit's notice its rows are read. The commit hook runs
/// just before the commit lands, so a row read at once from another connection
/// may not be there yet.
const LANDING: Duration = Duration::from_millis(50);

/// Tables nobody watches: bookkeeping, and rows that belong to one person
/// (their sessions and tokens), which no other member should hear about.
const SILENT: &[&str] = &[
    "_sqlx_migrations",
    "meta",
    "sessions",
    "api_tokens",
    "personal_tokens",
    "invites",
    "repo_locks",
    "checkouts",
];

/// Columns of `runs` a live run rewrites every few seconds. A change to these
/// alone is not something a screen shows, so it is not announced; otherwise a
/// running agent would reload every watcher on each heartbeat.
const RUN_BOOKKEEPING: &[&str] = &[
    "last_heartbeat_at",
    "pid",
    "pgid",
    "peak_memory_bytes",
    "cpu_cores",
    "disk_growth_bytes",
];

/// One row a committed transaction inserted, updated or deleted.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Touched {
    table: String,
    rowid: i64,
    deleted: bool,
}

/// What changed for one workspace. `workspace_id` is `None` when the rows could
/// not be placed in a workspace (a deleted row is gone by the time it is looked
/// up, and some tables belong to the whole server): every watcher hears those.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Change {
    pub workspace_id: Option<Uuid>,
    pub tables: Vec<String>,
    pub issue_ids: Vec<Uuid>,
    pub run_ids: Vec<Uuid>,
}

/// The sending side, kept by the database handle and by every connection's hooks.
#[derive(Clone)]
pub struct Changes {
    touched: mpsc::UnboundedSender<Vec<Touched>>,
    events: broadcast::Sender<Arc<Change>>,
}

impl Changes {
    /// A hub nothing reads from yet. [`Changes::publish_from`] starts the task
    /// that turns touched rows into events.
    pub fn new() -> (Self, Inbox) {
        let (touched, inbox) = mpsc::unbounded_channel();
        let (events, _) = broadcast::channel(256);
        (Self { touched, events }, Inbox(inbox))
    }

    /// A hub for a database nobody subscribes to, such as one a test builds by
    /// hand: hooks may be installed, and what they report is dropped.
    pub fn detached() -> Self {
        Self::new().0
    }

    /// Every event from now on. A receiver that falls behind is told so by the
    /// channel (`Lagged`) rather than being handed a growing queue.
    pub fn subscribe(&self) -> broadcast::Receiver<Arc<Change>> {
        self.events.subscribe()
    }

    /// Installs the hooks on one connection. Called for each connection the
    /// pool opens.
    pub fn watch(&self, handle: &mut LockedSqliteHandle<'_>) {
        // What the open transaction has touched so far. Only this connection's
        // hooks use it, one at a time; the mutex is what lets three closures
        // share it.
        let pending: Arc<Mutex<Vec<Touched>>> = Arc::default();

        let noted = pending.clone();
        handle.set_update_hook(move |change| {
            if silent(change.table) {
                return;
            }
            if let Ok(mut noted) = noted.lock() {
                noted.push(Touched {
                    table: change.table.to_string(),
                    rowid: change.rowid,
                    deleted: matches!(change.operation, SqliteOperation::Delete),
                });
            }
        });

        let committed = pending.clone();
        let touched = self.touched.clone();
        handle.set_commit_hook(move || {
            if let Ok(mut committed) = committed.lock() {
                if !committed.is_empty() {
                    let _ = touched.send(std::mem::take(&mut *committed));
                }
            }
            // `true` lets the commit go ahead; this hook only listens.
            true
        });

        handle.set_rollback_hook(move || {
            if let Ok(mut pending) = pending.lock() {
                pending.clear();
            }
        });
    }

    /// Starts the task that reads where each touched row belongs and publishes
    /// the events. It ends when the pool is closed.
    pub fn publish_from(&self, pool: SqlitePool, inbox: Inbox) {
        let events = self.events.clone();
        tokio::spawn(async move {
            let mut inbox = inbox.0;
            let mut resolver = Resolver::default();
            while let Some(mut batch) = inbox.recv().await {
                // The commit hook runs just before the commit lands, and more
                // writes usually follow at once: wait, then read them together.
                let settle = tokio::time::sleep(COALESCE);
                tokio::pin!(settle);
                let mut newest = tokio::time::Instant::now();
                loop {
                    tokio::select! {
                        more = inbox.recv() => match more {
                            Some(more) => {
                                batch.extend(more);
                                newest = tokio::time::Instant::now();
                            }
                            None => break,
                        },
                        _ = &mut settle => break,
                    }
                }
                // A notice that arrived as the window closed is for a commit
                // that may still be landing. Reading its rows now would find
                // nothing, and the change would go out to every workspace
                // with no ids, as if the rows had been deleted.
                tokio::time::sleep_until(newest + LANDING).await;
                if pool.is_closed() {
                    break;
                }
                for change in resolver.resolve(&pool, batch).await {
                    // No receiver is not an error: nobody is watching.
                    let _ = events.send(Arc::new(change));
                }
            }
        });
    }
}

/// One message of the `workspaceChanges` subscription.
#[derive(Debug, Clone, Default, PartialEq, Eq, async_graphql::SimpleObject)]
pub struct WorkspaceChange {
    /// The tables that changed, by name.
    pub tables: Vec<String>,
    /// The tasks the changed rows belong to, where that is known.
    pub issue_ids: Vec<Uuid>,
    /// The runs the changed rows belong to, where that is known.
    pub run_ids: Vec<Uuid>,
    /// True when this watcher fell behind and events were dropped: whatever it
    /// shows may be stale, so it should reload all of it.
    pub reload_all: bool,
}

/// What `user` should hear about `workspace`, until they stop being a member of
/// it or the server goes away. Changes that could not be placed in a workspace
/// are included: they carry a table name and no ids.
pub fn watch_workspace(
    changes: &Changes,
    pool: SqlitePool,
    workspace: Uuid,
    user: Uuid,
) -> impl futures::Stream<Item = WorkspaceChange> + Send + 'static {
    futures::stream::unfold(
        (changes.subscribe(), pool),
        move |(mut events, pool)| async move {
            loop {
                let change = match events.recv().await {
                    Ok(change) => change,
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        let reload = WorkspaceChange {
                            reload_all: true,
                            ..WorkspaceChange::default()
                        };
                        return Some((reload, (events, pool)));
                    }
                    Err(broadcast::error::RecvError::Closed) => return None,
                };
                if change.workspace_id.is_some_and(|id| id != workspace) {
                    continue;
                }
                // Membership was checked when the subscription started; it is
                // checked again whenever it may have changed, and a person who
                // was removed hears nothing more.
                let membership = change
                    .tables
                    .iter()
                    .any(|table| table == "workspace_members" || table == "users");
                if membership && !is_member(&pool, workspace, user).await {
                    return None;
                }
                let message = WorkspaceChange {
                    tables: change.tables.clone(),
                    issue_ids: change.issue_ids.clone(),
                    run_ids: change.run_ids.clone(),
                    reload_all: false,
                };
                return Some((message, (events, pool)));
            }
        },
    )
}

async fn is_member(pool: &SqlitePool, workspace: Uuid, user: Uuid) -> bool {
    sqlx::query_scalar::<_, i64>(
        "select count(*) from workspace_members where workspace_id = ? and user_id = ?",
    )
    .bind(workspace)
    .bind(user)
    .fetch_one(pool)
    .await
    // A failed check is not a reason to keep sending.
    .is_ok_and(|members| members > 0)
}

/// The receiving end of the touched rows, handed to [`Changes::publish_from`].
pub struct Inbox(mpsc::UnboundedReceiver<Vec<Touched>>);

fn silent(table: &str) -> bool {
    SILENT.contains(&table) || table.starts_with("sqlite_") || table.starts_with("memories_fts")
}

/// How to read one table's rows: the query that answers which workspace, task
/// and run a row belongs to.
struct Plan {
    sql: String,
    /// Whether the query also returns a fingerprint of the columns a screen
    /// shows, so a rewrite of bookkeeping columns can be told apart.
    fingerprinted: bool,
}

#[derive(Default)]
struct Resolver {
    /// `None` for a table that cannot be read by rowid.
    plans: HashMap<String, Option<Plan>>,
    /// The last fingerprint seen for each fingerprinted row.
    fingerprints: HashMap<(String, i64), String>,
}

impl Resolver {
    async fn resolve(&mut self, pool: &SqlitePool, batch: Vec<Touched>) -> Vec<Change> {
        let mut by_workspace: HashMap<Option<Uuid>, Gathered> = HashMap::new();
        let mut seen = HashSet::new();
        for touched in batch {
            if !seen.insert(touched.clone()) {
                continue;
            }
            let placed = if touched.deleted {
                self.fingerprints
                    .remove(&(touched.table.clone(), touched.rowid));
                None
            } else {
                match self.place(pool, &touched).await {
                    Ok(Placed::Unchanged) => continue,
                    Ok(Placed::At(placed)) => Some(placed),
                    Ok(Placed::Gone) => None,
                    Err(error) => {
                        tracing::debug!(table = %touched.table, %error, "could not place a changed row");
                        None
                    }
                }
            };
            let (workspace, issue, run) = placed.unwrap_or_default();
            let gathered = by_workspace.entry(workspace).or_default();
            gathered.tables.insert(touched.table);
            gathered.issues.extend(issue);
            gathered.runs.extend(run);
        }
        // Finished runs are never touched again; do not remember them forever.
        if self.fingerprints.len() > 4096 {
            self.fingerprints.clear();
        }
        by_workspace
            .into_iter()
            .map(|(workspace_id, gathered)| Change {
                workspace_id,
                tables: gathered.tables.into_iter().collect(),
                issue_ids: gathered.issues.into_iter().collect(),
                run_ids: gathered.runs.into_iter().collect(),
            })
            .collect()
    }

    async fn place(&mut self, pool: &SqlitePool, touched: &Touched) -> anyhow::Result<Placed> {
        if !self.plans.contains_key(&touched.table) {
            let plan = plan(pool, &touched.table).await?;
            self.plans.insert(touched.table.clone(), plan);
        }
        let Some(plan) = self.plans.get(&touched.table).and_then(Option::as_ref) else {
            return Ok(Placed::Gone);
        };
        let read = || {
            sqlx::query(&plan.sql)
                .bind(touched.rowid)
                .fetch_optional(pool)
        };
        let row: Option<SqliteRow> = match read().await? {
            Some(row) => Some(row),
            // The row was written, not deleted, and is not there: its commit
            // is slow to land (a busy disk). Look once more before treating
            // it as gone.
            None => {
                tokio::time::sleep(LANDING * 2).await;
                read().await?
            }
        };
        let Some(row) = row else {
            return Ok(Placed::Gone);
        };
        if plan.fingerprinted {
            let fingerprint: String = row.try_get("fingerprint")?;
            let key = (touched.table.clone(), touched.rowid);
            if self.fingerprints.get(&key) == Some(&fingerprint) {
                return Ok(Placed::Unchanged);
            }
            self.fingerprints.insert(key, fingerprint);
        }
        Ok(Placed::At((
            id(&row, "workspace"),
            id(&row, "issue"),
            id(&row, "run"),
        )))
    }
}

#[derive(Default)]
struct Gathered {
    tables: BTreeSet<String>,
    issues: BTreeSet<Uuid>,
    runs: BTreeSet<Uuid>,
}

enum Placed {
    /// The workspace, task and run the row belongs to, where it has them.
    At((Option<Uuid>, Option<Uuid>, Option<Uuid>)),
    /// The row is no longer there to be read.
    Gone,
    /// Only bookkeeping columns were rewritten.
    Unchanged,
}

/// An id column, however the table stores it: most hold 16 bytes, a few text.
fn id(row: &SqliteRow, column: &str) -> Option<Uuid> {
    if let Ok(value) = row.try_get::<Option<Uuid>, _>(column) {
        return value;
    }
    row.try_get::<Option<String>, _>(column)
        .ok()
        .flatten()
        .and_then(|text| Uuid::parse_str(&text).ok())
}

/// Builds the query for one table from its columns, so a table added by a later
/// migration is placed without anyone remembering to list it here.
async fn plan(pool: &SqlitePool, table: &str) -> anyhow::Result<Option<Plan>> {
    let columns: Vec<String> = sqlx::query_scalar("select name from pragma_table_info(?)")
        .bind(table)
        .fetch_all(pool)
        .await?;
    if columns.is_empty() {
        return Ok(None);
    }
    let has = |name: &str| columns.iter().any(|column| column == name);

    // The workspace, by the nearest thing the row points at.
    let mut workspace = Vec::new();
    if table == "workspaces" {
        workspace.push("t.id".to_string());
    }
    if has("workspace_id") {
        workspace.push("t.workspace_id".to_string());
    }
    if has("issue_id") {
        workspace.push("(select workspace_id from issues where id = t.issue_id)".to_string());
    }
    if has("run_id") {
        workspace.push(
            "(select i.workspace_id from runs r join issues i on i.id = r.issue_id where r.id = t.run_id)"
                .to_string(),
        );
    }
    if has("artifact_id") {
        workspace.push("(select workspace_id from artifacts where id = t.artifact_id)".to_string());
    }
    if has("agent_id") {
        workspace.push("(select workspace_id from agents where id = t.agent_id)".to_string());
    }
    if has("project_id") {
        workspace.push("(select workspace_id from projects where id = t.project_id)".to_string());
    }
    if has("repo_id") {
        workspace.push(
            "(select p.workspace_id from repos r join projects p on p.id = r.project_id where r.id = t.repo_id)"
                .to_string(),
        );
    }
    let workspace = match workspace.len() {
        0 => "null".to_string(),
        1 => workspace.remove(0),
        _ => format!("coalesce({})", workspace.join(", ")),
    };

    let issue = if table == "issues" {
        "t.id"
    } else if has("issue_id") {
        "t.issue_id"
    } else if has("run_id") {
        "(select issue_id from runs where id = t.run_id)"
    } else {
        "null"
    };
    let run = if table == "runs" {
        "t.id"
    } else if has("run_id") {
        "t.run_id"
    } else {
        "null"
    };

    let fingerprinted = table == "runs";
    let fingerprint = if fingerprinted {
        columns
            .iter()
            .filter(|column| !RUN_BOOKKEEPING.contains(&column.as_str()))
            .map(|column| format!("quote(t.\"{column}\")"))
            .collect::<Vec<_>>()
            .join(" || ',' || ")
    } else {
        "null".to_string()
    };

    Ok(Some(Plan {
        sql: format!(
            "select {workspace} as workspace, {issue} as issue, {run} as run, {fingerprint} as fingerprint \
               from \"{table}\" t where t.rowid = ?"
        ),
        fingerprinted,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;

    struct Fixture {
        db: Db,
        workspace: Uuid,
        events: broadcast::Receiver<Arc<Change>>,
        dir: std::path::PathBuf,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    async fn fixture() -> Fixture {
        let dir = std::env::temp_dir().join(format!("hulahoop-changes-{}", Uuid::now_v7()));
        let db = Db::open(&dir).await.unwrap();
        let workspace = db.seed_local().await.unwrap();
        // Seeding wrote rows of its own; start listening after they settle.
        tokio::time::sleep(COALESCE * 3).await;
        let events = db.changes.subscribe();
        Fixture {
            db,
            workspace,
            events,
            dir,
        }
    }

    /// Everything published until the hub has been quiet for a while.
    async fn settle(events: &mut broadcast::Receiver<Arc<Change>>) -> Vec<Change> {
        let mut seen = Vec::new();
        while let Ok(Ok(change)) = tokio::time::timeout(COALESCE * 4, events.recv()).await {
            seen.push((*change).clone());
        }
        seen
    }

    async fn workspace(db: &Db, name: &str) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query(
            "insert into workspaces (id, name, slug, default_prefix, created_at) values (?, ?, ?, 'OTH', ?)",
        )
        .bind(id)
        .bind(name)
        .bind(name.to_lowercase())
        .bind(crate::db::now_rfc3339())
        .execute(&db.pool)
        .await
        .unwrap();
        id
    }

    async fn issue(db: &Db, workspace: Uuid, key: &str) -> Uuid {
        let id = Uuid::now_v7();
        let now = crate::db::now_rfc3339();
        sqlx::query(
            "insert into issues (id, workspace_id, issue_key, title, created_at, updated_at) values (?, ?, ?, 'A task', ?, ?)",
        )
        .bind(id)
        .bind(workspace)
        .bind(key)
        .bind(&now)
        .bind(&now)
        .execute(&db.pool)
        .await
        .unwrap();
        id
    }

    async fn comment(db: &Db, issue: Uuid) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query(
            "insert into comments (id, issue_id, author_type, body, created_at) values (?, ?, 'human', 'hello', ?)",
        )
        .bind(id)
        .bind(issue)
        .bind(crate::db::now_rfc3339())
        .execute(&db.pool)
        .await
        .unwrap();
        id
    }

    #[tokio::test]
    async fn a_write_is_announced_to_its_workspace_with_its_task() {
        let mut f = fixture().await;
        let task = issue(&f.db, f.workspace, "LOC-1").await;
        comment(&f.db, task).await;

        let seen = settle(&mut f.events).await;
        assert_eq!(seen.len(), 1, "a burst of writes is one event: {seen:?}");
        assert_eq!(seen[0].workspace_id, Some(f.workspace));
        assert_eq!(seen[0].tables, vec!["comments", "issues"]);
        assert_eq!(seen[0].issue_ids, vec![task]);
    }

    /// The commit hook speaks just before its commit lands. A row that is not
    /// there yet when it is first read is read once more, so the change is
    /// still addressed to its workspace and names its task. Without that it
    /// went to every workspace with no ids, as a deleted row does.
    #[tokio::test]
    async fn a_row_whose_commit_is_still_landing_is_placed_once_it_lands() {
        let f = fixture().await;
        let task = issue(&f.db, f.workspace, "LOC-1").await;
        // The row is written now and its commit lands a little later. Writing
        // it before the notice leaves only the commit to the timer: a slow
        // machine that took longer than the second look to insert the row made
        // this test fail without any fault in the code.
        let mut tx = f.db.pool.begin().await.unwrap();
        let rowid = sqlx::query(
            "insert into comments (id, issue_id, author_type, body, created_at) values (?, ?, 'human', 'late', ?)",
        )
        .bind(Uuid::now_v7())
        .bind(task)
        .bind(crate::db::now_rfc3339())
        .execute(&mut *tx)
        .await
        .unwrap()
        .last_insert_rowid();
        let lands = tokio::spawn(async move {
            tokio::time::sleep(LANDING).await;
            tx.commit().await.unwrap();
        });

        let noticed = vec![Touched {
            table: "comments".to_string(),
            rowid,
            deleted: false,
        }];
        let changes = Resolver::default().resolve(&f.db.pool, noticed).await;
        lands.await.unwrap();

        assert_eq!(
            changes,
            vec![Change {
                workspace_id: Some(f.workspace),
                tables: vec!["comments".to_string()],
                issue_ids: vec![task],
                run_ids: Vec::new(),
            }]
        );
    }

    #[tokio::test]
    async fn a_rolled_back_transaction_announces_nothing() {
        let mut f = fixture().await;
        let task = issue(&f.db, f.workspace, "LOC-1").await;
        settle(&mut f.events).await;

        let mut tx = f.db.pool.begin().await.unwrap();
        sqlx::query("update issues set title = 'Renamed' where id = ?")
            .bind(task)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.rollback().await.unwrap();

        assert_eq!(settle(&mut f.events).await, Vec::new());
    }

    #[tokio::test]
    async fn another_workspaces_write_is_addressed_to_that_workspace() {
        let mut f = fixture().await;
        let other = workspace(&f.db, "Other").await;
        settle(&mut f.events).await;

        let task = issue(&f.db, other, "OTH-1").await;
        comment(&f.db, task).await;

        let seen = settle(&mut f.events).await;
        assert_eq!(seen.len(), 1, "{seen:?}");
        assert_eq!(seen[0].workspace_id, Some(other));
        assert_ne!(seen[0].workspace_id, Some(f.workspace));
    }

    #[tokio::test]
    async fn a_deleted_row_is_announced_by_table_alone() {
        let mut f = fixture().await;
        let task = issue(&f.db, f.workspace, "LOC-1").await;
        let note = comment(&f.db, task).await;
        settle(&mut f.events).await;

        sqlx::query("delete from comments where id = ?")
            .bind(note)
            .execute(&f.db.pool)
            .await
            .unwrap();

        let seen = settle(&mut f.events).await;
        assert_eq!(seen.len(), 1, "{seen:?}");
        // The row is gone, so nothing says whose it was: every watcher hears
        // that a comment went, and no ids travel with it.
        assert_eq!(seen[0].workspace_id, None);
        assert_eq!(seen[0].tables, vec!["comments"]);
        assert!(seen[0].issue_ids.is_empty());
    }

    #[tokio::test]
    async fn a_heartbeat_is_not_announced_but_a_status_change_is() {
        let mut f = fixture().await;
        let task = issue(&f.db, f.workspace, "LOC-1").await;
        let agent = Uuid::now_v7();
        let now = crate::db::now_rfc3339();
        sqlx::query(
            "insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?, ?, 'Developer', 'fake', '', ?, ?)",
        )
        .bind(agent)
        .bind(f.workspace)
        .bind(&now)
        .bind(&now)
        .execute(&f.db.pool)
        .await
        .unwrap();
        let run = Uuid::now_v7();
        sqlx::query(
            "insert into runs (id, issue_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, created_at)
             values (?, ?, ?, 1, 'main', '', '', 'running', ?)",
        )
        .bind(run)
        .bind(task)
        .bind(agent)
        .bind(&now)
        .execute(&f.db.pool)
        .await
        .unwrap();
        let seen = settle(&mut f.events).await;
        assert!(
            seen.iter().any(|change| change.run_ids == vec![run]),
            "the new run is announced: {seen:?}"
        );

        for beat in 0..3 {
            sqlx::query(
                "update runs set last_heartbeat_at = ?, pid = ?, peak_memory_bytes = ? where id = ?",
            )
            .bind(format!("2026-01-01T00:00:0{beat}Z"))
            .bind(4000 + beat)
            .bind(1_000_000 * (beat + 1))
            .bind(run)
            .execute(&f.db.pool)
            .await
            .unwrap();
        }
        assert_eq!(
            settle(&mut f.events).await,
            Vec::new(),
            "heartbeats and resource samples are bookkeeping"
        );

        sqlx::query("update runs set status = 'succeeded' where id = ?")
            .bind(run)
            .execute(&f.db.pool)
            .await
            .unwrap();
        let seen = settle(&mut f.events).await;
        assert_eq!(seen.len(), 1, "{seen:?}");
        assert_eq!(seen[0].tables, vec!["runs"]);
        assert_eq!(seen[0].run_ids, vec![run]);
        assert_eq!(seen[0].issue_ids, vec![task]);
    }

    type Messages = std::pin::Pin<Box<dyn futures::Stream<Item = async_graphql::Response> + Send>>;

    /// The `workspaceChanges` subscription as `user` would open it, started so
    /// that it hears whatever is written next.
    async fn subscribe(
        engine: &Arc<crate::engine::Engine>,
        workspace: Uuid,
        user: Uuid,
    ) -> (Messages, Option<async_graphql::Response>) {
        use futures::StreamExt;
        let schema = crate::gql::build_schema(engine.clone());
        let request = async_graphql::Request::new(format!(
            "subscription {{ workspaceChanges(workspaceId: \"{workspace}\") {{ tables issueIds runIds reloadAll }} }}"
        ))
        .data(crate::auth::CurrentUser { id: user });
        let mut messages: Messages = Box::pin(schema.execute_stream(request));
        // A refusal arrives at once; an accepted subscription says nothing yet.
        let first = tokio::time::timeout(COALESCE, messages.next())
            .await
            .ok()
            .flatten();
        (messages, first)
    }

    async fn person(db: &Db, name: &str) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query("insert into users (id, name, email, created_at) values (?, ?, ?, ?)")
            .bind(id)
            .bind(name)
            .bind(format!("{}@example.com", name.to_lowercase()))
            .bind(crate::db::now_rfc3339())
            .execute(&db.pool)
            .await
            .unwrap();
        id
    }

    async fn join(db: &Db, workspace: Uuid, user: Uuid) {
        sqlx::query(
            "insert into workspace_members (workspace_id, user_id, role) values (?, ?, 'member')",
        )
        .bind(workspace)
        .bind(user)
        .execute(&db.pool)
        .await
        .unwrap();
    }

    async fn next(messages: &mut Messages) -> Option<serde_json::Value> {
        use futures::StreamExt;
        let response = tokio::time::timeout(COALESCE * 6, messages.next())
            .await
            .ok()??;
        assert!(response.errors.is_empty(), "{:?}", response.errors);
        Some(response.data.into_json().unwrap()["workspaceChanges"].clone())
    }

    #[tokio::test]
    async fn a_member_hears_another_members_comment_and_nothing_from_elsewhere() {
        let f = fixture().await;
        let (home, dir) = (f.workspace, f.dir.clone());
        let other = workspace(&f.db, "Other").await;
        let elsewhere = issue(&f.db, other, "OTH-1").await;
        let task = issue(&f.db, home, "LOC-1").await;
        let ben = person(&f.db, "Ben").await;
        join(&f.db, home, ben).await;
        tokio::time::sleep(COALESCE * 3).await;
        let engine = Arc::new(crate::engine::Engine::new(Db {
            pool: f.db.pool.clone(),
            data_dir: dir,
            changes: f.db.changes.clone(),
        }));

        let (mut messages, refused) = subscribe(&engine, home, ben).await;
        assert!(refused.is_none(), "{refused:?}");

        // A write in a workspace Ben is not looking at, then one in his.
        comment(&f.db, elsewhere).await;
        tokio::time::sleep(COALESCE * 3).await;
        comment(&f.db, task).await;

        let heard = next(&mut messages).await.expect("Ben hears the comment");
        assert_eq!(heard["tables"], serde_json::json!(["comments"]));
        assert_eq!(heard["issueIds"], serde_json::json!([task.to_string()]));
        assert_eq!(heard["reloadAll"], false);
        assert!(next(&mut messages).await.is_none(), "and nothing else");
    }

    #[tokio::test]
    async fn someone_who_is_not_a_member_cannot_listen() {
        let f = fixture().await;
        let stranger = person(&f.db, "Eve").await;
        let engine = Arc::new(crate::engine::Engine::new(Db {
            pool: f.db.pool.clone(),
            data_dir: f.dir.clone(),
            changes: f.db.changes.clone(),
        }));
        let (_messages, refused) = subscribe(&engine, f.workspace, stranger).await;
        let refused = refused.expect("the subscription is refused at once");
        assert_eq!(
            refused.errors[0].message,
            "you are not a member of this workspace"
        );
    }

    #[tokio::test]
    async fn removing_a_member_ends_what_they_hear() {
        use futures::StreamExt;
        let f = fixture().await;
        let ben = person(&f.db, "Ben").await;
        join(&f.db, f.workspace, ben).await;
        let task = issue(&f.db, f.workspace, "LOC-1").await;
        tokio::time::sleep(COALESCE * 3).await;
        let engine = Arc::new(crate::engine::Engine::new(Db {
            pool: f.db.pool.clone(),
            data_dir: f.dir.clone(),
            changes: f.db.changes.clone(),
        }));
        let (mut messages, refused) = subscribe(&engine, f.workspace, ben).await;
        assert!(refused.is_none(), "{refused:?}");

        sqlx::query("delete from workspace_members where workspace_id = ? and user_id = ?")
            .bind(f.workspace)
            .bind(ben)
            .execute(&f.db.pool)
            .await
            .unwrap();
        let ended = tokio::time::timeout(COALESCE * 6, messages.next())
            .await
            .expect("the stream ends rather than going quiet");
        assert!(ended.is_none(), "{ended:?}");

        // Nothing written afterwards reaches them.
        comment(&f.db, task).await;
        assert!(tokio::time::timeout(COALESCE * 4, messages.next())
            .await
            .map_or(true, |message| message.is_none()));
    }

    #[tokio::test]
    async fn a_persons_own_rows_are_not_announced() {
        let mut f = fixture().await;
        let user = f.db.local_user_id().await.unwrap();
        sqlx::query(
            "insert into sessions (token_hash, user_id, created_at, expires_at) values ('abc', ?, ?, ?)",
        )
        .bind(user)
        .bind(crate::db::now_rfc3339())
        .bind(4_102_444_800_i64)
        .execute(&f.db.pool)
        .await
        .unwrap();
        assert_eq!(settle(&mut f.events).await, Vec::new());
    }
}

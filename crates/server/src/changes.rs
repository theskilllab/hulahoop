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
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub mod heartbeat;

use crate::services::changes::Plan;
use crate::services::{ChangeService, MemberService};
use futures::stream;
use sea_orm::SqlxSqliteConnector;
use sqlx::sqlite::{LockedSqliteHandle, SqliteOperation};
use sqlx::SqlitePool;
use std::mem;
use tokio::sync::{broadcast, mpsc, watch};
use tokio::time;
use tokio::time::Instant;
use uuid::Uuid;

/// How long writes are gathered into one event. A turn that finishes writes a
/// dozen rows in a few milliseconds; a watcher should reload once.
pub const COALESCE: Duration = Duration::from_millis(300);

/// How long after a commit's notice its rows are read. The commit hook runs
/// just before the commit lands, so a row read at once from another connection
/// may not be there yet.
const LANDING: Duration = Duration::from_millis(50);

/// How much longer, in multiples of [`LANDING`], to wait before each further
/// look for a written row that is not there yet: 0.7 seconds in all. A row
/// given up on is announced to every workspace with no ids, so each watcher
/// reloads everything; waiting a little longer on a busy machine is cheaper.
const LATE_LOOKS: [u32; 3] = [2, 4, 8];

/// Tables nobody watches: bookkeeping, and rows that belong to one person
/// (their sessions and tokens), which no other member should hear about.
const SILENT: &[&str] = &[
    "_sqlx_migrations",
    "seaql_migrations",
    "meta",
    "sessions",
    "api_tokens",
    "personal_tokens",
    "invites",
    "repo_locks",
    "checkouts",
    "push_devices",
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
    /// Notices the commit hooks have handed to the publisher.
    noticed: Arc<AtomicU64>,
    /// Notices the publisher has finished with, their events sent.
    published: watch::Receiver<u64>,
}

impl Changes {
    /// A hub nothing reads from yet. [`Changes::publish_from`] starts the task
    /// that turns touched rows into events.
    pub fn new() -> (Self, Inbox) {
        let (touched, notices) = mpsc::unbounded_channel();
        let (events, _) = broadcast::channel(256);
        let (done, published) = watch::channel(0);
        let hub = Self {
            touched,
            events,
            noticed: Arc::default(),
            published,
        };
        (hub, Inbox { notices, done })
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
        let noticed = self.noticed.clone();
        handle.set_commit_hook(move || {
            if let Ok(mut committed) = committed.lock() {
                // Only a notice that reached the publisher is counted, so a
                // hub with no publisher never makes `settled` wait.
                if !committed.is_empty() && touched.send(mem::take(&mut *committed)).is_ok() {
                    noticed.fetch_add(1, Ordering::SeqCst);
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
            let Inbox { mut notices, done } = inbox;
            let mut resolver = Resolver::default();
            while let Some(mut batch) = notices.recv().await {
                let mut gathered: u64 = 1;
                // The commit hook runs just before the commit lands, and more
                // writes usually follow at once: wait, then read them together.
                let settle = time::sleep(COALESCE);
                tokio::pin!(settle);
                let mut newest = Instant::now();
                loop {
                    tokio::select! {
                        more = notices.recv() => match more {
                            Some(more) => {
                                batch.extend(more);
                                gathered += 1;
                                newest = Instant::now();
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
                time::sleep_until(newest + LANDING).await;
                if pool.is_closed() {
                    break;
                }
                for change in resolver.resolve(&pool, batch).await {
                    // No receiver is not an error: nobody is watching.
                    let _ = events.send(Arc::new(change));
                }
                // After the events, so a subscriber holds them once
                // `settled` returns.
                done.send_modify(|published| *published += gathered);
            }
        });
    }

    /// Waits until every write whose commit had returned when this was called
    /// has been published: its events are sent to every subscriber. For tests,
    /// and for anything that must read after the feed is quiet. Returns at
    /// once when the publisher is gone (a detached hub, a closed pool).
    pub async fn settled(&self) {
        let target = self.noticed.load(Ordering::SeqCst);
        // `>=`: the publisher can finish a notice before its hook has
        // counted it.
        let _ = self
            .published
            .clone()
            .wait_for(|published| *published >= target)
            .await;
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
    stream::unfold(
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
    let connection = SqlxSqliteConnector::from_sqlx_sqlite_pool(pool.clone());
    // A failed check is not a reason to keep sending.
    MemberService::is_member_in(&connection, workspace, user)
        .await
        .unwrap_or(false)
}

/// The receiving end of the touched rows, handed to [`Changes::publish_from`].
pub struct Inbox {
    notices: mpsc::UnboundedReceiver<Vec<Touched>>,
    /// How many notices have been published, read by [`Changes::settled`].
    done: watch::Sender<u64>,
}

fn silent(table: &str) -> bool {
    SILENT.contains(&table) || table.starts_with("sqlite_") || table.starts_with("memories_fts")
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
        let rows = ChangeService::new(pool);
        if !self.plans.contains_key(&touched.table) {
            let plan = rows.plan(&touched.table).await?;
            self.plans.insert(touched.table.clone(), plan);
        }
        let Some(plan) = self.plans.get(&touched.table).and_then(Option::as_ref) else {
            return Ok(Placed::Gone);
        };
        // The row was written, not deleted. When it is not there, its commit
        // is slow to land (a busy disk), so it is looked for again, a little
        // later each time, before it is treated as gone.
        let mut found = rows.locate(plan, touched.rowid).await?;
        for wait in LATE_LOOKS {
            if found.is_some() {
                break;
            }
            time::sleep(LANDING * wait).await;
            found = rows.locate(plan, touched.rowid).await?;
        }
        let Some(found) = found else {
            return Ok(Placed::Gone);
        };
        if let Some(fingerprint) = found.fingerprint {
            let key = (touched.table.clone(), touched.rowid);
            if self.fingerprints.get(&key) == Some(&fingerprint) {
                return Ok(Placed::Unchanged);
            }
            self.fingerprints.insert(key, fingerprint);
        }
        Ok(Placed::At((
            found.workspace_id,
            found.issue_id,
            found.run_id,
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

#[cfg(test)]
#[path = "changes/tests/orm.rs"]
mod orm_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::CurrentUser;
    use crate::db;
    use crate::db::Db;
    use crate::engine::Engine;
    use crate::gql;
    use hulahoop_core::{contract, SQLITE_BUSY_TIMEOUT_MS};
    use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
    use std::path::{Path, PathBuf};
    use std::pin::Pin;
    use std::str::FromStr;
    use std::{env, fs};
    use tokio::time;

    struct Fixture {
        db: Db,
        workspace: Uuid,
        events: broadcast::Receiver<Arc<Change>>,
        dir: PathBuf,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    async fn fixture() -> Fixture {
        let dir = env::temp_dir().join(format!("hulahoop-changes-{}", Uuid::now_v7()));
        let db = Db::open(&dir).await.unwrap();
        let workspace = db.seed_local().await.unwrap();
        // Seeding wrote rows of its own; start listening once they are out.
        db.changes.settled().await;
        let events = db.changes.subscribe();
        Fixture {
            db,
            workspace,
            events,
            dir,
        }
    }

    /// Everything published for the writes made so far. It waits on the hub's
    /// own signal, not on a clock, so a slow machine only makes it slower.
    async fn settle(f: &mut Fixture) -> Vec<Change> {
        f.db.changes.settled().await;
        drain(&mut f.events)
    }

    fn drain(events: &mut broadcast::Receiver<Arc<Change>>) -> Vec<Change> {
        let mut seen = Vec::new();
        while let Ok(change) = events.try_recv() {
            seen.push((*change).clone());
        }
        seen
    }

    /// A second pool on the fixture's database whose writes go to a hub of its
    /// own, with no publisher started: what it writes waits in the inbox until
    /// the test hands it to [`Changes::publish_from`].
    async fn unpublished(dir: &Path) -> (SqlitePool, Changes, Inbox) {
        let (changes, inbox) = Changes::new();
        let pool = watched_by(dir, &changes).await;
        (pool, changes, inbox)
    }

    /// A second pool on the database in `dir` whose connections report to `hub`.
    async fn watched_by(dir: &Path, hub: &Changes) -> SqlitePool {
        let file = contract::database_file(dir);
        let options = SqliteConnectOptions::from_str(&format!("sqlite://{}", file.display()))
            .unwrap()
            .busy_timeout(Duration::from_millis(SQLITE_BUSY_TIMEOUT_MS as u64))
            .journal_mode(SqliteJournalMode::Wal)
            .foreign_keys(true);
        let hooks = hub.clone();
        SqlitePoolOptions::new()
            .max_connections(2)
            .after_connect(move |connection, _| {
                let hooks = hooks.clone();
                Box::pin(async move {
                    hooks.watch(&mut connection.lock_handle().await?);
                    Ok(())
                })
            })
            .connect_with(options)
            .await
            .unwrap()
    }

    async fn workspace(db: &Db, name: &str) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query(
            "insert into workspaces (id, name, slug, default_prefix, created_at) values (?, ?, ?, 'OTH', ?)",
        )
        .bind(id)
        .bind(name)
        .bind(name.to_lowercase())
        .bind(db::now_rfc3339())
        .execute(&db.pool)
        .await
        .unwrap();
        id
    }

    async fn issue(pool: &SqlitePool, workspace: Uuid, key: &str) -> Uuid {
        let id = Uuid::now_v7();
        let now = db::now_rfc3339();
        sqlx::query(
            "insert into issues (id, workspace_id, issue_key, title, created_at, updated_at) values (?, ?, ?, 'A task', ?, ?)",
        )
        .bind(id)
        .bind(workspace)
        .bind(key)
        .bind(&now)
        .bind(&now)
        .execute(pool)
        .await
        .unwrap();
        id
    }

    async fn comment(pool: &SqlitePool, issue: Uuid) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query(
            "insert into comments (id, issue_id, author_type, body, created_at) values (?, ?, 'human', 'hello', ?)",
        )
        .bind(id)
        .bind(issue)
        .bind(db::now_rfc3339())
        .execute(pool)
        .await
        .unwrap();
        id
    }

    /// Two commits, both made before the publisher looks, so they are in one
    /// window however slow the machine is. One transaction would not do: one
    /// commit is one notice, and the test would pass with no gathering at all.
    #[tokio::test]
    async fn a_write_is_announced_to_its_workspace_with_its_task() {
        let f = fixture().await;
        let (pool, changes, inbox) = unpublished(&f.dir).await;
        let task = issue(&pool, f.workspace, "LOC-1").await;
        comment(&pool, task).await;

        let mut events = changes.subscribe();
        changes.publish_from(pool.clone(), inbox);
        changes.settled().await;
        let seen = drain(&mut events);
        assert_eq!(seen.len(), 1, "a burst of writes is one event: {seen:?}");
        assert_eq!(seen[0].workspace_id, Some(f.workspace));
        assert_eq!(seen[0].tables, vec!["comments", "issues"]);
        assert_eq!(seen[0].issue_ids, vec![task]);
    }

    /// The signal the tests wait on: once it returns, the events for every
    /// write already committed are in the subscriber's queue.
    #[tokio::test]
    async fn settled_returns_once_the_events_of_a_commit_are_sent() {
        let mut f = fixture().await;
        let task = issue(&f.db.pool, f.workspace, "LOC-1").await;
        f.db.changes.settled().await;

        let seen = drain(&mut f.events);
        assert_eq!(seen.len(), 1, "{seen:?}");
        assert_eq!(seen[0].issue_ids, vec![task]);
    }

    /// A hub whose publisher has not started has published nothing, so it is
    /// not settled. A slow machine can only make the timeout pass sooner.
    #[tokio::test]
    async fn a_write_nobody_has_published_is_not_settled() {
        let f = fixture().await;
        let (pool, changes, _inbox) = unpublished(&f.dir).await;
        issue(&pool, f.workspace, "LOC-1").await;

        let waited = time::timeout(Duration::from_millis(200), changes.settled()).await;
        assert!(waited.is_err(), "settled before anything was published");
    }

    /// Nothing will ever publish for a hub with no inbox, and nothing should
    /// wait on it: a test database built by hand uses one.
    #[tokio::test]
    async fn a_detached_hub_is_settled_at_once() {
        let f = fixture().await;
        let detached = Changes::detached();
        let pool = watched_by(&f.dir, &detached).await;
        issue(&pool, f.workspace, "LOC-1").await;

        time::timeout(Duration::from_secs(30), detached.settled())
            .await
            .expect("a detached hub does not wait");
    }

    /// The commit hook speaks just before its commit lands. A row that is not
    /// there yet when it is first read is read once more, so the change is
    /// still addressed to its workspace and names its task. Without that it
    /// went to every workspace with no ids, as a deleted row does.
    #[tokio::test]
    async fn a_row_whose_commit_is_still_landing_is_placed_once_it_lands() {
        let f = fixture().await;
        let task = issue(&f.db.pool, f.workspace, "LOC-1").await;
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
        .bind(db::now_rfc3339())
        .execute(&mut *tx)
        .await
        .unwrap()
        .last_insert_rowid();
        // Later than the first two looks, as on a busy machine.
        let lands = tokio::spawn(async move {
            time::sleep(LANDING * 5).await;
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
        let task = issue(&f.db.pool, f.workspace, "LOC-1").await;
        settle(&mut f).await;

        let mut tx = f.db.pool.begin().await.unwrap();
        sqlx::query("update issues set title = 'Renamed' where id = ?")
            .bind(task)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.rollback().await.unwrap();

        assert_eq!(settle(&mut f).await, Vec::new());
    }

    #[tokio::test]
    async fn another_workspaces_write_is_addressed_to_that_workspace() {
        let mut f = fixture().await;
        let other = workspace(&f.db, "Other").await;
        settle(&mut f).await;

        let task = issue(&f.db.pool, other, "OTH-1").await;
        comment(&f.db.pool, task).await;

        // Two commits may be one event or two; this test is about where
        // they go, so every one of them must go to the other workspace.
        let seen = settle(&mut f).await;
        assert!(!seen.is_empty(), "the writes are announced");
        assert!(
            seen.iter().all(|change| change.workspace_id == Some(other)),
            "{seen:?}"
        );
    }

    /// The Inbox reloads its proposals on this event, so a proposal an agent
    /// files reaches the count without a reload.
    #[tokio::test]
    async fn a_new_proposal_is_announced_to_its_workspace() {
        let mut f = fixture().await;
        let task = issue(&f.db.pool, f.workspace, "LOC-1").await;
        settle(&mut f).await;

        sqlx::query(
            "insert into task_proposals (id, workspace_id, issue_id, title, body, reason, created_at) values (?, ?, ?, 'Retry', 'what', 'why', ?)",
        )
        .bind(Uuid::now_v7())
        .bind(f.workspace)
        .bind(task)
        .bind(db::now_rfc3339())
        .execute(&f.db.pool)
        .await
        .unwrap();

        let seen = settle(&mut f).await;
        assert_eq!(seen.len(), 1, "{seen:?}");
        assert_eq!(seen[0].workspace_id, Some(f.workspace));
        assert_eq!(seen[0].tables, vec!["task_proposals"]);
    }

    #[tokio::test]
    async fn a_deleted_row_is_announced_by_table_alone() {
        let mut f = fixture().await;
        let task = issue(&f.db.pool, f.workspace, "LOC-1").await;
        let note = comment(&f.db.pool, task).await;
        settle(&mut f).await;

        sqlx::query("delete from comments where id = ?")
            .bind(note)
            .execute(&f.db.pool)
            .await
            .unwrap();

        let seen = settle(&mut f).await;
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
        let task = issue(&f.db.pool, f.workspace, "LOC-1").await;
        let agent = Uuid::now_v7();
        let now = db::now_rfc3339();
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
        let seen = settle(&mut f).await;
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
            settle(&mut f).await,
            Vec::new(),
            "heartbeats and resource samples are bookkeeping"
        );

        sqlx::query("update runs set status = 'succeeded' where id = ?")
            .bind(run)
            .execute(&f.db.pool)
            .await
            .unwrap();
        let seen = settle(&mut f).await;
        assert_eq!(seen.len(), 1, "{seen:?}");
        assert_eq!(seen[0].tables, vec!["runs"]);
        assert_eq!(seen[0].run_ids, vec![run]);
        assert_eq!(seen[0].issue_ids, vec![task]);
    }

    type Messages = Pin<Box<dyn futures::Stream<Item = async_graphql::Response> + Send>>;

    /// The `workspaceChanges` subscription as `user` would open it, started so
    /// that it hears whatever is written next.
    async fn subscribe(
        engine: &Arc<Engine>,
        workspace: Uuid,
        user: Uuid,
    ) -> (Messages, Option<async_graphql::Response>) {
        use futures::StreamExt;
        let changes = &engine.db.changes;
        let listeners = changes.events.receiver_count();
        let schema = gql::build_schema(engine.clone());
        let request = async_graphql::Request::new(format!(
            "subscription {{ workspaceChanges(workspaceId: \"{workspace}\") {{ tables issueIds runIds reloadAll }} }}"
        ))
        .data(CurrentUser { id: user });
        let mut messages: Messages = Box::pin(schema.execute_stream(request));
        // A refusal is the first message; an accepted subscription says nothing
        // yet but starts listening for changes. Waiting for either, rather than
        // for a fixed time, keeps a slow machine from checking membership only
        // after the test has moved on.
        let started = async {
            tokio::select! {
                refused = messages.next() => refused,
                () = listening(changes, listeners) => None,
            }
        };
        let first = time::timeout(Duration::from_secs(30), started)
            .await
            .expect("the subscription is refused or starts listening");
        (messages, first)
    }

    async fn listening(changes: &Changes, before: usize) {
        while changes.events.receiver_count() <= before {
            time::sleep(Duration::from_millis(10)).await;
        }
    }

    async fn person(db: &Db, name: &str) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query("insert into users (id, name, email, created_at) values (?, ?, ?, ?)")
            .bind(id)
            .bind(name)
            .bind(format!("{}@example.com", name.to_lowercase()))
            .bind(db::now_rfc3339())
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

    /// The next message, once everything written so far is published. The
    /// guard only turns a hang into a failure; it returns as soon as the
    /// message is there.
    async fn heard(changes: &Changes, messages: &mut Messages) -> Option<serde_json::Value> {
        use futures::StreamExt;
        changes.settled().await;
        let response = time::timeout(Duration::from_secs(30), messages.next())
            .await
            .expect("the stream answers or ends")?;
        assert!(response.errors.is_empty(), "{:?}", response.errors);
        Some(response.data.into_json().unwrap()["workspaceChanges"].clone())
    }

    /// True when nothing more comes, or the stream has ended. Everything is
    /// already published, so the stream has only queued events to skip; 200 ms
    /// is ample for that. A slow machine can make this pass wrongly, never
    /// fail wrongly.
    async fn nothing_more(changes: &Changes, messages: &mut Messages) -> bool {
        use futures::StreamExt;
        changes.settled().await;
        time::timeout(Duration::from_millis(200), messages.next())
            .await
            .map_or(true, |message| message.is_none())
    }

    #[tokio::test]
    async fn a_member_hears_another_members_comment_and_nothing_from_elsewhere() {
        let f = fixture().await;
        let (home, dir) = (f.workspace, f.dir.clone());
        let other = workspace(&f.db, "Other").await;
        let elsewhere = issue(&f.db.pool, other, "OTH-1").await;
        let task = issue(&f.db.pool, home, "LOC-1").await;
        let ben = person(&f.db, "Ben").await;
        join(&f.db, home, ben).await;
        f.db.changes.settled().await;
        let engine = Arc::new(Engine::new(Db {
            pool: f.db.pool.clone(),
            orm: f.db.orm.clone(),
            data_dir: dir,
            changes: f.db.changes.clone(),
        }));

        let (mut messages, refused) = subscribe(&engine, home, ben).await;
        assert!(refused.is_none(), "{refused:?}");

        // A write in a workspace Ben is not looking at, then one in his.
        comment(&f.db.pool, elsewhere).await;
        f.db.changes.settled().await;
        comment(&f.db.pool, task).await;

        let heard = heard(&f.db.changes, &mut messages)
            .await
            .expect("Ben hears the comment");
        assert_eq!(heard["tables"], serde_json::json!(["comments"]));
        assert_eq!(heard["issueIds"], serde_json::json!([task.to_string()]));
        assert_eq!(heard["reloadAll"], false);
        assert!(
            nothing_more(&f.db.changes, &mut messages).await,
            "and nothing else"
        );
    }

    #[tokio::test]
    async fn someone_who_is_not_a_member_cannot_listen() {
        let f = fixture().await;
        let stranger = person(&f.db, "Eve").await;
        let engine = Arc::new(Engine::new(Db {
            pool: f.db.pool.clone(),
            orm: f.db.orm.clone(),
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
        let f = fixture().await;
        let ben = person(&f.db, "Ben").await;
        join(&f.db, f.workspace, ben).await;
        let task = issue(&f.db.pool, f.workspace, "LOC-1").await;
        f.db.changes.settled().await;
        let engine = Arc::new(Engine::new(Db {
            pool: f.db.pool.clone(),
            orm: f.db.orm.clone(),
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
        let ended = heard(&f.db.changes, &mut messages).await;
        assert!(ended.is_none(), "the stream ends: {ended:?}");

        // Nothing written afterwards reaches them.
        comment(&f.db.pool, task).await;
        assert!(nothing_more(&f.db.changes, &mut messages).await);
    }

    #[tokio::test]
    async fn a_persons_own_rows_are_not_announced() {
        let mut f = fixture().await;
        let user = f.db.local_user_id().await.unwrap();
        sqlx::query(
            "insert into sessions (token_hash, user_id, created_at, expires_at) values ('abc', ?, ?, ?)",
        )
        .bind(user)
        .bind(db::now_rfc3339())
        .bind(4_102_444_800_i64)
        .execute(&f.db.pool)
        .await
        .unwrap();
        assert_eq!(settle(&mut f).await, Vec::new());
    }
}

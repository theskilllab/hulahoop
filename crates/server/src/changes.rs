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
mod tests;

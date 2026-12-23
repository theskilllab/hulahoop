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

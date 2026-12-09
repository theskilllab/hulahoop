//! Acceptance test for Done-when 7 of "A parent's status follows its
//! sub-tasks": parents that exist at upgrade get their derived status at the
//! first start, through `Engine::follow_all_parents` (plan D9), which the
//! server calls at every start.
//!
//! A parent a person closed, and a parent blocked on its own question, are
//! left where they are.

use chrono::Utc;
use hulahoop_server::db::Db;
use hulahoop_server::engine::Engine;
use hulahoop_server::services::IssueService;
use hulahoop_server::tasks::NewIssue;
use std::path::PathBuf;
use std::{env, fs};
use uuid::Uuid;

struct Fixture {
    engine: Engine,
    workspace: Uuid,
    dir: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

async fn fixture() -> Fixture {
    let dir = env::temp_dir().join(format!("hulahoop-parent-upgrade-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    Fixture {
        engine: Engine::new(db),
        workspace,
        dir,
    }
}

impl Fixture {
    async fn file(&self, title: &str) -> Uuid {
        self.engine
            .create_issue(NewIssue {
                workspace_id: Some(self.workspace),
                title: title.into(),
                ..NewIssue::default()
            })
            .await
            .unwrap()
            .id
    }

    /// A parent stored in `parent_status`, with sub-tasks stored in
    /// `statuses`. Everything is written by SQL, as an older server left it.
    async fn family(&self, title: &str, parent_status: &str, statuses: &[&str]) -> Uuid {
        let parent = self.file(title).await;
        for (i, status) in statuses.iter().enumerate() {
            let sub = self.file(&format!("{title} part {}", i + 1)).await;
            self.engine.link_sub_task(sub, parent).await.unwrap();
            self.put(sub, status).await;
        }
        self.put(parent, parent_status).await;
        parent
    }

    async fn put(&self, task: Uuid, status: &str) {
        let merged = (status == "done").then(Utc::now);
        sqlx::query("update issues set status = ?, merged_at = ? where id = ?")
            .bind(status)
            .bind(merged)
            .bind(task)
            .execute(&self.engine.db.pool)
            .await
            .unwrap();
    }

    async fn status(&self, task: Uuid) -> String {
        IssueService::new(&self.engine.db)
            .get(task)
            .await
            .unwrap()
            .status
    }
}

/// Done when 7: every parent is worked out once at start; a cancelled parent
/// and one waiting for its own answer are untouched.
#[tokio::test]
async fn parents_that_exist_at_upgrade_get_their_derived_status_at_start() {
    let f = fixture().await;
    let started = f
        .family("Started", "backlog", &["in_progress", "backlog"])
        .await;
    let queued = f.family("Queued", "backlog", &["todo", "backlog"]).await;
    let reviewed = f
        .family("Reviewed", "todo", &["done", "in_review", "cancelled"])
        .await;
    let finished = f.family("Finished", "in_progress", &["done", "done"]).await;
    let closed_early = f.family("Closed early", "done", &["done", "backlog"]).await;
    let cancelled = f.family("Cancelled", "cancelled", &["todo"]).await;
    let waiting = f.family("Waiting", "blocked", &["todo"]).await;
    let question = Uuid::now_v7();
    sqlx::query("insert into comments (id, issue_id, author_type, body, created_at) values (?, ?, 'agent', 'Split it in two?', ?)")
        .bind(question).bind(waiting).bind(Utc::now().to_rfc3339())
        .execute(&f.engine.db.pool).await.unwrap();
    sqlx::query(
        "update issues set status_before_blocked = 'todo', pinned_comment_id = ? where id = ?",
    )
    .bind(question)
    .bind(waiting)
    .execute(&f.engine.db.pool)
    .await
    .unwrap();

    f.engine.follow_all_parents().await.unwrap();

    assert_eq!(f.status(started).await, "in_progress");
    assert_eq!(f.status(queued).await, "todo");
    assert_eq!(f.status(reviewed).await, "in_review");
    assert_eq!(f.status(finished).await, "done");
    assert_eq!(
        f.status(closed_early).await,
        "in_progress",
        "nobody sets a parent's status directly"
    );
    assert_eq!(f.status(cancelled).await, "cancelled", "a person closed it");
    assert_eq!(
        f.status(waiting).await,
        "blocked",
        "it waits for its answer"
    );

    f.engine.follow_all_parents().await.unwrap();
    assert_eq!(f.status(started).await, "in_progress", "idempotent");
}

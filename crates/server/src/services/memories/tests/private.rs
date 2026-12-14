//! A person's save and the private notes only they see.

use super::*;
use crate::db::Db;
use chrono::Utc;
use std::path::PathBuf;
use std::{env, fs};

struct World {
    dir: PathBuf,
    db: Db,
    workspace: Uuid,
    owner: Uuid,
    other: Uuid,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

async fn world() -> World {
    let dir = env::temp_dir().join(format!("hulahoop-memories-private-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let owner = db.local_user_id().await.unwrap();
    let other = Uuid::now_v7();
    sqlx::query(
        "insert into users (id, name, email, created_at) values (?, 'Bo', 'bo@example.test', ?)",
    )
    .bind(other)
    .bind(Utc::now().to_rfc3339())
    .execute(&db.pool)
    .await
    .unwrap();
    World {
        dir,
        db,
        workspace,
        owner,
        other,
    }
}

impl World {
    fn note(&self, private_to: Option<Uuid>, title: &str, body: &str) -> NewMemory {
        NewMemory {
            workspace_id: self.workspace,
            scope: "person".into(),
            scope_ref: private_to.map_or_else(|| "Rosa".into(), |id| id.to_string()),
            kind: "preference".into(),
            title: title.into(),
            body: body.into(),
            source_issue_id: None,
            source_run_id: None,
            source_comment_id: None,
            author: "human".into(),
            private_to,
        }
    }

    async fn remember(&self, new: &NewMemory, replaces: Option<Uuid>) -> Remembered {
        MemoryService::new(&self.db)
            .remember(new, replaces, self.owner)
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn a_changed_twin_is_replaced_and_forgetting_the_new_note_revives_it() {
    let w = world().await;
    let notes = MemoryService::new(&w.db);
    let first = w
        .remember(&w.note(Some(w.owner), "Short replies", "One line."), None)
        .await;
    assert_eq!(first.outcome, Outcome::Added);
    let before = notes.get(first.id).await.unwrap();
    let same = w
        .remember(&w.note(Some(w.owner), "Short replies", "One line."), None)
        .await;
    assert_eq!(same.outcome, Outcome::AlreadySaved);
    assert_eq!(same.id, first.id);
    let changed = w
        .remember(&w.note(Some(w.owner), "Short replies", "Two lines."), None)
        .await;
    assert_eq!(changed.outcome, Outcome::Replaced(first.id));
    assert_eq!(
        notes.get(first.id).await.unwrap().replaced_by,
        Some(changed.id)
    );
    notes.forget(changed.id).await.unwrap();
    let after = notes.get(first.id).await.unwrap();
    assert_eq!(after.replaced_by, None);
    assert_eq!(after.updated_at, before.updated_at);
}

#[tokio::test]
async fn a_private_note_twins_no_shared_note_and_another_cannot_replace_it() {
    let w = world().await;
    let shared = w
        .remember(&w.note(None, "Short replies", "One line."), None)
        .await;
    let private = w
        .remember(&w.note(Some(w.owner), "Short replies", "One line."), None)
        .await;
    assert_eq!(private.outcome, Outcome::Added);
    assert_ne!(private.id, shared.id);
    let refused = MemoryService::new(&w.db)
        .remember(
            &w.note(Some(w.other), "Short replies", "Mine now."),
            Some(private.id),
            w.other,
        )
        .await
        .unwrap_err();
    assert_eq!(
        refused.to_string(),
        format!(
            "replaces must name a live note in the same place: {}",
            private.id
        )
    );
}

#[tokio::test]
async fn list_leaves_private_notes_out_and_list_for_adds_only_the_readers_own() {
    let w = world().await;
    let notes = MemoryService::new(&w.db);
    let mine = w
        .remember(&w.note(Some(w.owner), "Mine", "Body."), None)
        .await;
    let theirs = w.note(Some(w.other), "Theirs", "Body.");
    notes.remember(&theirs, None, w.other).await.unwrap();
    let shared = w.remember(&w.note(None, "Shared", "Body."), None).await;
    let listed = |found: Vec<Memory>| found.into_iter().map(|n| n.id).collect::<Vec<_>>();
    let all = notes.list(w.workspace, None, None, false).await.unwrap();
    assert_eq!(listed(all), [shared.id]);
    let own = notes
        .list_for(w.workspace, w.owner, Some("person"), None, false)
        .await
        .unwrap();
    assert_eq!(listed(own), [shared.id, mine.id]);
    assert!(notes.hidden_from(mine.id, w.other).await.unwrap());
    assert!(!notes.hidden_from(mine.id, w.owner).await.unwrap());
    assert!(!notes.hidden_from(Uuid::now_v7(), w.other).await.unwrap());
}

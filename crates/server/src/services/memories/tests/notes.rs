use super::*;
use crate::db::Db;
use std::path::PathBuf;
use std::{env, fs};

struct World {
    dir: PathBuf,
    engine: Engine,
    workspace: Uuid,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

async fn world() -> World {
    let dir = env::temp_dir().join(format!("hulahoop-memory-notes-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    World {
        dir,
        engine: Engine::new(db),
        workspace,
    }
}

async fn add(w: &World, scope: &str, who: &str, title: &str, body: &str) -> Memory {
    MemoryService::new(&w.engine.db)
        .create(w.workspace, scope, who, "fact", title, body)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_person_adds_lists_and_searches_memories() {
    let w = world().await;
    add(&w, "workspace", "", "envrc blocked", "run through direnv").await;
    add(
        &w,
        "person",
        "Sam",
        "likes short summaries",
        "keep handovers brief",
    )
    .await;
    let all = MemoryService::new(&w.engine.db)
        .list(w.workspace, None, None, false)
        .await
        .unwrap();
    assert_eq!(all.len(), 2);
    let people = MemoryService::new(&w.engine.db)
        .list(w.workspace, Some("person"), None, false)
        .await
        .unwrap();
    assert_eq!(people.len(), 1);
    assert_eq!(people[0].author, "human");
    let found = MemoryService::new(&w.engine.db)
        .list(w.workspace, None, Some("direnv"), false)
        .await
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].title, "envrc blocked");
    // Only punctuation is a search that can match nothing, not everything.
    let none = MemoryService::new(&w.engine.db)
        .list(w.workspace, None, Some("!!"), false)
        .await
        .unwrap();
    assert!(none.is_empty());
}

#[tokio::test]
async fn bad_input_is_refused() {
    let w = world().await;
    let memories = MemoryService::new(&w.engine.db);
    let create =
        |scope: &'static str, who: &'static str, kind: &'static str, title: &'static str| {
            memories.create(w.workspace, scope, who, kind, title, "body")
        };
    assert!(create("galaxy", "", "fact", "t").await.is_err());
    assert!(create("workspace", "", "rumour", "t").await.is_err());
    assert!(create("workspace", "", "fact", "  ").await.is_err());
    assert!(create("person", "", "fact", "t").await.is_err());
    assert!(create("workspace", "x", "fact", "t").await.is_err());
    let missing = Uuid::now_v7().to_string();
    let error = MemoryService::new(&w.engine.db)
        .create(w.workspace, "project", &missing, "fact", "t", "b")
        .await;
    assert!(error.is_err());
}

#[tokio::test]
async fn editing_changes_the_text_and_the_full_text_index_follows() {
    let w = world().await;
    let note = add(&w, "workspace", "", "old title", "stale words").await;
    let edited = MemoryService::new(&w.engine.db)
        .edit(
            note.id,
            Some("gotcha"),
            Some("new title"),
            Some("fresh words"),
        )
        .await
        .unwrap();
    assert_eq!(
        (edited.kind.as_str(), edited.title.as_str()),
        ("gotcha", "new title")
    );
    let memories = MemoryService::new(&w.engine.db);
    let by = |q: &'static str| memories.list(w.workspace, None, Some(q), false);
    assert!(by("stale").await.unwrap().is_empty());
    assert_eq!(by("fresh").await.unwrap().len(), 1);
    assert!(MemoryService::new(&w.engine.db)
        .edit(note.id, Some("rumour"), None, None)
        .await
        .is_err());
}

#[tokio::test]
async fn archived_notes_leave_the_list_and_forgotten_ones_are_gone() {
    let w = world().await;
    let note = add(&w, "workspace", "", "kept for now", "something").await;
    MemoryService::new(&w.engine.db)
        .archive(note.id, true)
        .await
        .unwrap();
    assert!(MemoryService::new(&w.engine.db)
        .list(w.workspace, None, None, false)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        MemoryService::new(&w.engine.db)
            .list(w.workspace, None, None, true)
            .await
            .unwrap()
            .len(),
        1
    );
    MemoryService::new(&w.engine.db)
        .archive(note.id, false)
        .await
        .unwrap();
    assert_eq!(
        MemoryService::new(&w.engine.db)
            .list(w.workspace, None, None, false)
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(MemoryService::new(&w.engine.db)
        .forget(note.id)
        .await
        .unwrap());
    assert!(!MemoryService::new(&w.engine.db)
        .forget(note.id)
        .await
        .unwrap());
    assert!(MemoryService::new(&w.engine.db)
        .list(w.workspace, None, None, true)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn lumi_reads_the_same_memories() {
    let w = world().await;
    add(&w, "workspace", "", "envrc blocked", "run through direnv").await;
    let snapshot = w.engine.lumi_snapshot(w.workspace).await.unwrap();
    assert_eq!(snapshot["memories"][0]["title"], "envrc blocked");
}

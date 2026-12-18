//! Searching the notes list: the words narrow the list and nothing else
//! about it changes, neither its order nor what the other filters leave out.

use super::*;
use crate::services::testing::TestDb;

/// Bodies with no words in common but `direnv`, picked by a note's minute.
const BODIES: [&str; 5] = [
    "unused",
    "pins the toolchain before every cargo build",
    "loads secrets from the keychain at login",
    "reloads quietly when flake inputs change",
    "exports node and pnpm paths into shells",
];

struct World {
    db: TestDb,
    workspace: Uuid,
    owner: Uuid,
}

async fn world() -> World {
    let (db, workspace) = TestDb::new("memories-search").await;
    let owner = db.local_user_id().await.unwrap();
    World {
        db,
        workspace,
        owner,
    }
}

impl World {
    fn service(&self) -> MemoryService<'_> {
        MemoryService::new(&self.db)
    }

    /// A shared note whose last change is `minute` past the hour. Each test
    /// gives its notes unlike words, so none is saved as another's twin.
    async fn note(
        &self,
        workspace: Uuid,
        scope: &str,
        who: &str,
        title: &str,
        minute: u32,
    ) -> Uuid {
        let body = format!("direnv {}", BODIES[minute as usize / 10]);
        let id = self
            .service()
            .create(workspace, scope, who, "fact", title, &body)
            .await
            .unwrap()
            .id;
        self.touch(id, minute).await;
        id
    }

    /// A note only `owner` sees.
    async fn private(&self, title: &str, minute: u32) -> Uuid {
        let new = NewMemory {
            workspace_id: self.workspace,
            scope: "person".into(),
            scope_ref: self.owner.to_string(),
            kind: "preference".into(),
            title: title.into(),
            body: format!("direnv {}", BODIES[minute as usize / 10]),
            source_issue_id: None,
            source_run_id: None,
            source_comment_id: None,
            author: "human".into(),
            private_to: Some(self.owner),
        };
        self.service().save(&new).await.unwrap();
        let id = sqlx::query_scalar("select id from memories where title = ?")
            .bind(title)
            .fetch_one(&self.db.pool)
            .await
            .unwrap();
        self.touch(id, minute).await;
        id
    }

    async fn touch(&self, id: Uuid, minute: u32) {
        sqlx::query("update memories set updated_at = ? where id = ?")
            .bind(format!("2026-12-01T10:{minute:02}:00+00:00"))
            .bind(id)
            .execute(&self.db.pool)
            .await
            .unwrap();
    }

    async fn listed(&self, scope: Option<&str>, query: Option<&str>, archived: bool) -> Vec<Uuid> {
        self.service()
            .list(self.workspace, scope, query, archived)
            .await
            .unwrap()
            .iter()
            .map(|note| note.id)
            .collect()
    }
}

#[tokio::test]
async fn a_search_keeps_the_newest_change_first() {
    let w = world().await;
    let middle = w
        .note(w.workspace, "workspace", "", "toolchain pinning", 20)
        .await;
    let newest = w
        .note(w.workspace, "workspace", "", "newest flake reload", 30)
        .await;
    let oldest = w
        .note(w.workspace, "workspace", "", "oldest build note", 10)
        .await;

    assert_eq!(
        w.listed(None, Some("direnv"), false).await,
        vec![newest, middle, oldest]
    );
    assert_eq!(w.listed(None, Some("newest"), false).await, vec![newest]);
}

#[tokio::test]
async fn a_search_stays_in_its_workspace() {
    let w = world().await;
    let other = Uuid::now_v7();
    sqlx::query(
        "insert into workspaces (id, name, slug, created_at) values (?, 'Other', 'other', ?)",
    )
    .bind(other)
    .bind("2026-12-01T09:00:00+00:00")
    .execute(&w.db.pool)
    .await
    .unwrap();
    let here = w
        .note(w.workspace, "workspace", "", "local keychain", 10)
        .await;
    w.note(other, "workspace", "", "remote cargo", 20).await;

    assert_eq!(w.listed(None, Some("direnv"), false).await, vec![here]);
}

#[tokio::test]
async fn a_search_keeps_the_scope_archive_and_private_filters() {
    let w = world().await;
    let shared = w
        .note(w.workspace, "workspace", "", "shared build", 10)
        .await;
    let person = w
        .note(w.workspace, "person", "Sam", "Sam keychain", 20)
        .await;
    let archived = w
        .note(w.workspace, "workspace", "", "archived reload", 30)
        .await;
    w.service().archive(archived, true).await.unwrap();
    w.touch(archived, 30).await;
    let mine = w.private("my shell paths", 40).await;

    assert_eq!(
        w.listed(None, Some("direnv"), false).await,
        vec![person, shared]
    );
    assert_eq!(
        w.listed(Some("person"), Some("direnv"), false).await,
        vec![person]
    );
    assert_eq!(
        w.listed(None, Some("direnv"), true).await,
        vec![archived, person, shared]
    );

    let for_owner: Vec<Uuid> = w
        .service()
        .list_for(w.workspace, w.owner, None, Some("direnv"), false)
        .await
        .unwrap()
        .iter()
        .map(|note| note.id)
        .collect();
    assert_eq!(for_owner, vec![mine, person, shared]);
    let only_mine: Vec<Uuid> = w
        .service()
        .list_for(w.workspace, w.owner, None, Some("pnpm"), false)
        .await
        .unwrap()
        .iter()
        .map(|note| note.id)
        .collect();
    assert_eq!(only_mine, vec![mine]);
}

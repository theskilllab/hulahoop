//! The reads behind the notes Lumi is given: the asker's own, and the shared
//! ones by search or by recency.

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
    project: Uuid,
    repo: Uuid,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

async fn world() -> World {
    let dir = env::temp_dir().join(format!("hulahoop-memories-lumi-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let owner = db.local_user_id().await.unwrap();
    let (project, repo) = (Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now().to_rfc3339();
    sqlx::query("insert into projects (id, workspace_id, name, prefix, created_at) values (?,?,'Alpha','ALP',?)")
        .bind(project).bind(workspace).bind(&now)
        .execute(&db.pool).await.unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?,'alpha','/tmp/repo','1',?)")
        .bind(repo).bind(project).bind(&now)
        .execute(&db.pool).await.unwrap();
    World {
        dir,
        db,
        workspace,
        owner,
        project,
        repo,
    }
}

impl World {
    async fn save(&self, scope: &str, scope_ref: &str, kind: &str, title: &str) -> Uuid {
        self.save_new(NewMemory {
            workspace_id: self.workspace,
            scope: scope.into(),
            scope_ref: scope_ref.into(),
            kind: kind.into(),
            title: title.into(),
            body: format!("{title}, in a body."),
            source_issue_id: None,
            source_run_id: None,
            source_comment_id: None,
            author: "human".into(),
            private_to: None,
        })
        .await
    }

    async fn save_new(&self, new: NewMemory) -> Uuid {
        match MemoryService::new(&self.db).save(&new).await.unwrap() {
            Saved::Added(id) => id,
            other => panic!("{} was not added: {other:?}", new.title),
        }
    }

    async fn private(&self, title: &str) -> Uuid {
        let id = self.save("person", "Rosa", "preference", title).await;
        sqlx::query("update memories set private_to = ? where id = ?")
            .bind(self.owner)
            .bind(id)
            .execute(&self.db.pool)
            .await
            .unwrap();
        id
    }

    fn notes(&self) -> MemoryService<'_> {
        MemoryService::new(&self.db)
    }
}

fn titles(notes: &[LumiNote]) -> Vec<&str> {
    notes.iter().map(|n| n.title.as_str()).collect()
}

#[tokio::test]
async fn about_is_the_users_live_private_notes_newest_first_with_the_total() {
    let w = world().await;
    w.private("Walnuts first").await;
    let archived = w.private("Granite second").await;
    w.notes().archive(archived, true).await.unwrap();
    w.private("Tulips third").await;
    w.private("Comets fourth").await;
    w.save("workspace", "", "fact", "Harbours are shared").await;
    let (notes, total) = w.notes().about(w.workspace, w.owner, 2).await.unwrap();
    assert_eq!(titles(&notes), ["Comets fourth", "Tulips third"]);
    assert_eq!(total, 3);
    assert!(notes.iter().all(|n| n.of.is_none()));
    let other = Uuid::now_v7();
    let (none, zero) = w.notes().about(w.workspace, other, 12).await.unwrap();
    assert!(none.is_empty());
    assert_eq!(zero, 0);
}

#[tokio::test]
async fn shared_reads_leave_out_private_agent_and_onboarding_notes() {
    let w = world().await;
    let project = w.project.to_string();
    let repo = w.repo.to_string();
    w.save("workspace", "", "fact", "Deploys need a window")
        .await;
    w.save("project", &project, "decision", "Deploys go to Alpha first")
        .await;
    w.save("repository", &repo, "fact", "Deploys run from main")
        .await;
    w.save(
        "person",
        "Rosa",
        "preference",
        "Deploys are announced by Rosa",
    )
    .await;
    w.save("agent", "Developer", "gotcha", "Deploys need the flake")
        .await;
    w.save(
        "repository",
        &repo,
        ONBOARDING,
        "Deploys are set up with just",
    )
    .await;
    w.private("Deploys make me nervous").await;
    let recent = w.notes().shared_recent(w.workspace, 30).await.unwrap();
    let of: Vec<(&str, Option<&str>)> = recent
        .iter()
        .map(|n| (n.scope.as_str(), n.of.as_deref()))
        .collect();
    assert_eq!(
        of,
        [
            ("person", Some("Rosa")),
            ("repository", Some("alpha")),
            ("project", Some("Alpha")),
            ("workspace", None),
        ]
    );
    let words = fts_query("deploys").unwrap();
    let (matching, total) = w
        .notes()
        .shared_matching(w.workspace, &words, 2)
        .await
        .unwrap();
    assert_eq!(matching.len(), 2);
    assert_eq!(total, 4);
}

#[tokio::test]
async fn shared_matching_is_in_rank_order() {
    let w = world().await;
    w.save("workspace", "", "fact", "Lanterns light the meadow")
        .await;
    w.save(
        "workspace",
        "",
        "fact",
        "Lanterns lanterns lanterns everywhere",
    )
    .await;
    w.save("workspace", "", "fact", "Nothing to see").await;
    let words = fts_query("lanterns").unwrap();
    let (matching, total) = w
        .notes()
        .shared_matching(w.workspace, &words, 8)
        .await
        .unwrap();
    assert_eq!(
        titles(&matching),
        [
            "Lanterns lanterns lanterns everywhere",
            "Lanterns light the meadow"
        ]
    );
    assert_eq!(total, 2);
}

//! Notes that belong to one repository, and its onboarding note.

use super::*;
use crate::db::Db;
use crate::services::IssueService;
use chrono::{Duration, Utc};
use hulahoop_core::memory::{ONBOARDING_BODY_MAX, ONBOARDING_FILE};
use std::path::PathBuf;
use std::{env, fs};

const HOW_TO_WORK: &str =
    "## Testing\n\nRun `just test`.\n\n## One test\n\n`cargo test -p server name`";

/// A workspace with one project holding two repositories, A and B, and a task
/// in A.
struct World {
    dir: PathBuf,
    engine: Engine,
    workspace: Uuid,
    developer: Uuid,
    a: Uuid,
    b: Uuid,
    issue: Uuid,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

async fn world(tag: &str) -> World {
    let dir = env::temp_dir().join(format!("hulahoop-repo-notes-{tag}-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, a, b, issue, developer) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    let now = Utc::now() - Duration::days(3);
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?, 'Two',?)")
        .bind(project)
        .bind(workspace)
        .bind(now)
        .execute(&db.pool)
        .await
        .unwrap();
    for (id, name) in [(a, "alpha"), (b, "beta")] {
        sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?,?,'/tmp/repo','1',?)")
            .bind(id).bind(project).bind(name).bind(now).execute(&db.pool).await.unwrap();
    }
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,'Developer','pi','model-x',?,?)")
        .bind(developer).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, body, status, created_at, updated_at) values (?,?,?,?,'TWO-1',1,'Plain','','in_progress',?,?)")
        .bind(issue).bind(workspace).bind(project).bind(a).bind(now).bind(now)
        .execute(&db.pool).await.unwrap();
    World {
        dir,
        engine: Engine::new(db),
        workspace,
        developer,
        a,
        b,
        issue,
    }
}

impl World {
    fn note(&self, scope: &str, scope_ref: &str, kind: &str, title: &str, body: &str) -> NewMemory {
        NewMemory {
            workspace_id: self.workspace,
            scope: scope.into(),
            scope_ref: scope_ref.into(),
            kind: kind.into(),
            title: title.into(),
            body: body.into(),
            source_issue_id: Some(self.issue),
            source_run_id: None,
            source_comment_id: None,
            author: "Developer".into(),
            private_to: None,
        }
    }

    async fn save(&self, note: NewMemory) -> Saved {
        MemoryService::new(&self.engine.db)
            .save(&note)
            .await
            .unwrap()
    }

    async fn onboarding(&self, repo: Uuid, title: &str, body: &str) -> Saved {
        let note = self.note("repository", &repo.to_string(), "onboarding", title, body);
        self.save(note).await
    }

    async fn index(&self, repo: Option<Uuid>, agent: &str, budget: usize) -> MemoryIndex {
        let issue = IssueService::new(&self.engine.db)
            .get(self.issue)
            .await
            .unwrap();
        MemoryService::new(&self.engine.db)
            .index(&issue, repo, agent, budget)
            .await
            .unwrap()
    }

    /// Live onboarding notes of `repo`: (id, body, replaced_by).
    async fn onboarding_rows(&self, repo: Uuid) -> Vec<(Uuid, String, Option<Uuid>)> {
        sqlx::query_as(
            "select id, body, replaced_by from memories
             where scope = 'repository' and scope_ref = ? and kind = 'onboarding'
             order by created_at, rowid",
        )
        .bind(repo.to_string())
        .fetch_all(&self.engine.db.pool)
        .await
        .unwrap()
    }
}

/// Done when 1: any agent in A gets A's note; a run in B does not.
#[tokio::test]
async fn a_repository_note_reaches_every_agent_in_it_and_no_other_repository() {
    let w = world("reach").await;
    let a = w.a.to_string();
    w.save(w.note(
        "repository",
        &a,
        "gotcha",
        "alpha needs a socket",
        "start the daemon first",
    ))
    .await;
    for agent in ["Developer", "Reviewer"] {
        let index = w.index(Some(w.a), agent, 1500).await;
        assert!(
            index.index.contains("alpha needs a socket"),
            "{agent}: {}",
            index.index
        );
        assert!(index
            .notes
            .iter()
            .any(|n| n.body.contains("start the daemon")));
    }
    let other = w.index(Some(w.b), "Developer", 1500).await;
    assert!(
        !other.index.contains("alpha needs a socket"),
        "{}",
        other.index
    );
    assert!(other
        .notes
        .iter()
        .all(|n| !n.body.contains("start the daemon")));
    let none = w.index(None, "Developer", 1500).await;
    assert!(!none.index.contains("alpha needs a socket"));
}

/// Done when 2: the onboarding note is given whatever the budget.
#[tokio::test]
async fn the_onboarding_note_is_given_when_the_budget_is_used_up() {
    let w = world("budget").await;
    w.onboarding(w.a, "Working in alpha", HOW_TO_WORK).await;
    for i in 0..30 {
        let (title, body) = (format!("topic{i} unique{i}"), format!("body{i} words{i}"));
        w.save(w.note("workspace", "", "fact", &title, &body)).await;
    }
    for budget in [0, 40, 1500] {
        let index = w.index(Some(w.a), "Developer", budget).await;
        assert_eq!(index.notes[0].file, ONBOARDING_FILE, "budget {budget}");
        assert!(index.notes[0].body.contains("Working in alpha"));
        assert!(
            index.notes[0].body.contains(HOW_TO_WORK),
            "{}",
            index.notes[0].body
        );
        assert_eq!(index.onboarding, HOW_TO_WORK, "budget {budget}");
        assert!(!index.index.contains("Working in alpha"), "{}", index.index);
        let onboarding_id = w.onboarding_rows(w.a).await[0].0;
        assert!(index.used.contains(&onboarding_id), "budget {budget}");
    }
    let empty = w.index(Some(w.a), "Developer", 0).await;
    assert_eq!(empty.notes.len(), 1, "only the onboarding note fits in 0");
}

/// Done when 3: a run with no repository gets what it got before
/// repository notes existed.
#[tokio::test]
async fn a_run_with_no_repository_gets_the_same_notes_as_before() {
    let w = world("none").await;
    w.save(w.note(
        "workspace",
        "",
        "fact",
        "shared lesson",
        "everyone reads it",
    ))
    .await;
    w.save(w.note(
        "agent",
        "Developer",
        "preference",
        "short handovers",
        "keep them brief",
    ))
    .await;
    let before = w.index(None, "Developer", 1500).await;
    let (a, b) = (w.a.to_string(), w.b.to_string());
    w.save(w.note(
        "repository",
        &a,
        "gotcha",
        "alpha needs a socket",
        "start the daemon",
    ))
    .await;
    w.save(w.note(
        "repository",
        &b,
        "fact",
        "beta is generated",
        "never edit by hand",
    ))
    .await;
    w.onboarding(w.a, "Working in alpha", HOW_TO_WORK).await;
    let after = w.index(None, "Developer", 1500).await;
    assert_eq!(after.index, before.index);
    assert_eq!(after.notes, before.notes);
    assert_eq!(after.used, before.used);
    assert!(after.onboarding.is_empty());
    assert_eq!(before.notes.len(), 2);
}

#[tokio::test]
async fn a_repository_keeps_one_live_onboarding_note_and_its_history() {
    let w = world("replace").await;
    assert!(matches!(
        w.onboarding(w.a, "Working in alpha", "Run `just test`.")
            .await,
        Saved::Added(_)
    ));
    w.onboarding(w.b, "Working in beta", "Run `make check`.")
        .await;
    let second = w
        .onboarding(w.a, "Working in alpha", "Run `just test` and `just lint`.")
        .await;
    assert!(matches!(second, Saved::Replaced { .. }), "{second:?}");
    let rows = w.onboarding_rows(w.a).await;
    assert_eq!(rows.len(), 2, "the older one is kept");
    let live: Vec<_> = rows.iter().filter(|row| row.2.is_none()).collect();
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].1, "Run `just test` and `just lint`.");
    assert_eq!(rows[0].2, Some(rows[1].0), "the older points at the newer");
    let again = w
        .onboarding(w.a, "Working in alpha", "Run `just test` and `just lint`.")
        .await;
    assert_eq!(again, Saved::Skipped);
    assert_eq!(w.onboarding_rows(w.a).await.len(), 2);
    let beta = w.onboarding_rows(w.b).await;
    assert_eq!(beta.len(), 1);
    assert!(beta[0].2.is_none(), "B's onboarding note is untouched");
}

#[tokio::test]
async fn only_a_repository_has_an_onboarding_note() {
    let w = world("refuse").await;
    let memories = MemoryService::new(&w.engine.db);
    for (scope, scope_ref) in [("workspace", ""), ("agent", "Developer"), ("person", "Sam")] {
        let note = w.note(scope, scope_ref, "onboarding", "how to work", "steps");
        assert!(memories.save(&note).await.is_err(), "{scope}");
    }
    let unknown = Uuid::now_v7().to_string();
    assert!(memories
        .create(w.workspace, "repository", &unknown, "fact", "t", "b")
        .await
        .is_err());
    assert!(memories
        .create(w.workspace, "repository", "", "fact", "t", "b")
        .await
        .is_err());
    let made = memories
        .create(
            w.workspace,
            "repository",
            &w.a.to_string(),
            "fact",
            "t",
            "b",
        )
        .await
        .unwrap();
    assert_eq!(
        (made.scope.as_str(), made.scope_ref),
        ("repository", w.a.to_string())
    );
}

#[tokio::test]
async fn a_note_cannot_be_filed_under_another_workspaces_repository() {
    let w = world("foreign").await;
    let (other, project, repo) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now();
    sqlx::query(
        "insert into workspaces (id, name, slug, created_at) values (?, 'Other', 'other', ?)",
    )
    .bind(other)
    .bind(now)
    .execute(&w.engine.db.pool)
    .await
    .unwrap();
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?, 'Far',?)")
        .bind(project)
        .bind(other)
        .bind(now)
        .execute(&w.engine.db.pool)
        .await
        .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?,'gamma','/tmp/repo','1',?)")
        .bind(repo).bind(project).bind(now).execute(&w.engine.db.pool).await.unwrap();
    let memories = MemoryService::new(&w.engine.db);
    let repo = repo.to_string();
    assert!(memories
        .create(w.workspace, "repository", &repo, "fact", "t", "b")
        .await
        .is_err());
    assert!(memories
        .create(other, "repository", &repo, "fact", "t", "b")
        .await
        .is_ok());
}

#[tokio::test]
async fn an_ordinary_note_is_never_merged_into_the_onboarding_note() {
    let w = world("twin").await;
    let body = "Run just test for the whole suite and just lint after";
    w.onboarding(w.a, "How to test alpha", body).await;
    let a = w.a.to_string();
    let saved = w
        .save(w.note("repository", &a, "fact", "How to test alpha", body))
        .await;
    assert!(matches!(saved, Saved::Added(_)), "{saved:?}");
    let rows = w.onboarding_rows(w.a).await;
    assert_eq!(rows.len(), 1);
    assert!(rows[0].2.is_none());
}

#[tokio::test]
async fn an_idle_onboarding_note_is_never_archived() {
    let w = world("idle").await;
    w.onboarding(w.a, "Working in alpha", HOW_TO_WORK).await;
    sqlx::query("update memories set created_at = ?")
        .bind((Utc::now() - Duration::days(2)).to_rfc3339())
        .execute(&w.engine.db.pool)
        .await
        .unwrap();
    for _ in 0..=MEMORY_ARCHIVE_RUNS {
        sqlx::query("insert into runs (id, issue_id, agent_id, status, attempt, base_bookmark, prompt_revision, artifact_dir, created_at) values (?,?,?,'succeeded',1,'main','x','x',?)")
            .bind(Uuid::now_v7()).bind(w.issue).bind(w.developer)
            .bind(Utc::now() - Duration::days(1)).execute(&w.engine.db.pool).await.unwrap();
    }
    let index = w.index(Some(w.a), "Developer", 1500).await;
    assert!(index.expired.is_empty(), "{:?}", index.expired);
    assert_eq!(index.notes[0].file, ONBOARDING_FILE);
}

#[tokio::test]
async fn a_person_writes_an_onboarding_note_on_several_lines() {
    let w = world("person").await;
    let memories = MemoryService::new(&w.engine.db);
    let a = w.a.to_string();
    let note = memories
        .create(
            w.workspace,
            "repository",
            &a,
            "onboarding",
            "Working in alpha",
            HOW_TO_WORK,
        )
        .await
        .unwrap();
    assert_eq!(note.body, HOW_TO_WORK);
    let long = "x".repeat(ONBOARDING_BODY_MAX + 1);
    let clipped = memories
        .create(
            w.workspace,
            "repository",
            &a,
            "onboarding",
            "Working in alpha",
            &long,
        )
        .await
        .unwrap();
    assert_eq!(clipped.body.chars().count(), ONBOARDING_BODY_MAX);
    assert!(
        memories
            .edit(clipped.id, Some("fact"), None, None)
            .await
            .is_err(),
        "an onboarding note stays one"
    );
}

/// Two repositories onboarded at the same moment both keep their note.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_onboarding_notes_saved_at_once_are_both_kept() {
    let w = world("at-once").await;
    for round in 0..20 {
        let a = w.note(
            "repository",
            &w.a.to_string(),
            "onboarding",
            "Working in alpha",
            &format!("alpha {round}"),
        );
        let b = w.note(
            "repository",
            &w.b.to_string(),
            "onboarding",
            "Working in beta",
            &format!("beta {round}"),
        );
        let (service_a, service_b) = (
            MemoryService::new(&w.engine.db),
            MemoryService::new(&w.engine.db),
        );
        let (saved_a, saved_b) = tokio::join!(service_a.save(&a), service_b.save(&b));
        saved_a.unwrap_or_else(|error| panic!("round {round}, alpha: {error:#}"));
        saved_b.unwrap_or_else(|error| panic!("round {round}, beta: {error:#}"));
    }
    let service = MemoryService::new(&w.engine.db);
    let alpha = service.onboarding(w.a).await.unwrap().map(|note| note.body);
    let beta = service.onboarding(w.b).await.unwrap().map(|note| note.body);
    assert_eq!(alpha.as_deref(), Some("alpha 19"));
    assert_eq!(beta.as_deref(), Some("beta 19"));
}

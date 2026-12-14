use super::*;
use crate::db::Db;
use crate::engine;
use crate::engine::RunCompletion;
use crate::services::IssueService;
use chrono::Utc;
use hulahoop_core::memory::estimate_tokens;
use hulahoop_core::memory::MemoryLine;
use std::path::PathBuf;
use std::{env, fs};

const DOC: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: In progress\n\n## In progress\n\nUsers: @Developer\n\nNext: Done\n\n## Blocked\n\nUsers: human\n\nNext: In progress\n\n## Done\n\nUsers: human\n\nNext: none\n";

struct World {
    dir: PathBuf,
    engine: Engine,
    workspace: Uuid,
    developer: Uuid,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

async fn world(tag: &str) -> World {
    let dir = env::temp_dir().join(format!("hulahoop-memories-{tag}-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let developer = Uuid::now_v7();
    let now = Utc::now();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,'Developer','pi','model-x',?,?)")
            .bind(developer).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    let engine = Engine::new(db);
    engine.set_workflow(workspace, DOC).await.unwrap();
    World {
        dir,
        engine,
        workspace,
        developer,
    }
}

/// An in-progress task in a project, with no repository.
async fn task(w: &World, project: Option<Uuid>, number: i64) -> Uuid {
    let issue = Uuid::now_v7();
    let now = Utc::now();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,?,null,?,?,'Task','in_progress',?,?)")
            .bind(issue).bind(w.workspace).bind(project).bind(format!("TSK-{number}")).bind(number)
            .bind(now).bind(now).execute(&w.engine.db.pool).await.unwrap();
    issue
}

async fn project(w: &World, name: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?,?,?)")
        .bind(id)
        .bind(w.workspace)
        .bind(name)
        .bind(Utc::now())
        .execute(&w.engine.db.pool)
        .await
        .unwrap();
    id
}

/// A turn on `issue` that saves `notes` (scope, kind, title, body) the
/// way the `save_note` tool does, then finishes. A note that cannot be
/// saved is skipped, as the tool refuses it without failing the turn.
async fn finish(w: &World, issue: Uuid, notes: &[(&str, &str, &str, &str)]) {
    let run = w
        .engine
        .start_run(issue, Some(w.developer), None)
        .await
        .unwrap();
    let task = IssueService::new(&w.engine.db).get(issue).await.unwrap();
    for (scope, kind, title, body) in notes {
        let line = MemoryLine {
            scope: scope.to_string(),
            kind: kind.to_string(),
            title: title.to_string(),
            body: body.to_string(),
        };
        if let Ok(note) = MemoryService::new(&w.engine.db)
            .from_line(&run, &task, line)
            .await
        {
            MemoryService::new(&w.engine.db).save(&note).await.unwrap();
        }
    }
    engine::record_turn_result(&w.engine, run.id, Some("done"), None).await;
    let done: RunCompletion =
        serde_json::from_value(serde_json::json!({"status": "succeeded", "body": "Done."}))
            .unwrap();
    w.engine.complete_run(run.id, done).await.unwrap();
}

async fn titles(w: &World, scope: &str) -> Vec<String> {
    sqlx::query_scalar(
        "select title from memories where scope = ? and replaced_by is null order by created_at",
    )
    .bind(scope)
    .fetch_all(&w.engine.db.pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn a_saved_note_keeps_its_source() {
    let w = world("save").await;
    let p = project(&w, "Alpha").await;
    let issue = task(&w, Some(p), 1).await;
    finish(
        &w,
        issue,
        &[(
            "project",
            "gotcha",
            "envrc is blocked",
            "run commands via direnv exec",
        )],
    )
    .await;
    let (scope_ref, author, source): (String, String, Option<Uuid>) = sqlx::query_as(
        "select scope_ref, author, source_issue_id from memories where title = 'envrc is blocked'",
    )
    .fetch_one(&w.engine.db.pool)
    .await
    .unwrap();
    assert_eq!(scope_ref, p.to_string());
    assert_eq!(author, "Developer");
    assert_eq!(source, Some(issue));
}

#[tokio::test]
async fn a_near_duplicate_updates_instead_of_adding() {
    let w = world("dedupe").await;
    let issue = task(&w, None, 1).await;
    finish(
        &w,
        issue,
        &[("workspace", "gotcha", "envrc is blocked", "use direnv exec")],
    )
    .await;
    finish(
        &w,
        issue,
        &[(
            "workspace",
            "gotcha",
            "the envrc is blocked",
            "always use direnv exec",
        )],
    )
    .await;
    assert_eq!(titles(&w, "workspace").await.len(), 1);
    let body: String = sqlx::query_scalar("select title from memories")
        .fetch_one(&w.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(body, "the envrc is blocked");
}

#[tokio::test]
async fn unrelated_notes_in_one_scope_are_both_kept() {
    let w = world("distinct").await;
    let issue = task(&w, None, 1).await;
    finish(
        &w,
        issue,
        &[
            (
                "workspace",
                "fact",
                "the prototype is in the milestone zip",
                "open it first",
            ),
            (
                "workspace",
                "fact",
                "cache is cleared on deploy",
                "expect a slow first run",
            ),
        ],
    )
    .await;
    assert_eq!(titles(&w, "workspace").await.len(), 2);
}

#[tokio::test]
async fn a_changed_decision_replaces_the_older_one() {
    let w = world("replace").await;
    let p = project(&w, "Alpha").await;
    let issue = task(&w, Some(p), 1).await;
    finish(
        &w,
        issue,
        &[("project", "decision", "database choice", "use postgres")],
    )
    .await;
    finish(
        &w,
        issue,
        &[("project", "decision", "database choice", "use sqlite")],
    )
    .await;
    let (live, replaced): (i64, i64) = sqlx::query_as(
        "select sum(replaced_by is null), sum(replaced_by is not null) from memories",
    )
    .fetch_one(&w.engine.db.pool)
    .await
    .unwrap();
    assert_eq!((live, replaced), (1, 1));
    let body: String = sqlx::query_scalar("select body from memories where replaced_by is null")
        .fetch_one(&w.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(body, "use sqlite");
}

#[tokio::test]
async fn a_project_memory_is_kept_for_its_own_project_only() {
    let w = world("scope").await;
    let (a, b) = (project(&w, "Alpha").await, project(&w, "Beta").await);
    let (ia, ib) = (task(&w, Some(a), 1).await, task(&w, Some(b), 2).await);
    finish(&w, ia, &[("project", "fact", "deploy window", "fridays")]).await;
    finish(&w, ib, &[("project", "fact", "deploy window", "mondays")]).await;
    // The same words in two projects are two notes, not one update.
    let refs: Vec<String> = sqlx::query_scalar("select scope_ref from memories order by body")
        .fetch_all(&w.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(refs, vec![a.to_string(), b.to_string()]);
}

#[tokio::test]
async fn an_answered_question_is_saved_as_a_decision_for_the_project() {
    let w = world("answer").await;
    let p = project(&w, "Alpha").await;
    let issue = task(&w, Some(p), 1).await;
    let question = w
        .engine
        .comment(
            issue,
            hulahoop_core::AuthorType::Agent,
            None,
            "Use REST or GraphQL?",
            true,
        )
        .await
        .unwrap();
    w.engine
        .move_to(issue, hulahoop_core::IssueStatus::Blocked)
        .await
        .unwrap();
    w.engine
        .resume_issue(issue, "GraphQL, we already have a schema")
        .await
        .unwrap();
    let (kind, scope, comment, source): (String, String, Option<Uuid>, Option<Uuid>) =
        sqlx::query_as("select kind, scope, source_comment_id, source_issue_id from memories")
            .fetch_one(&w.engine.db.pool)
            .await
            .unwrap();
    assert_eq!((kind.as_str(), scope.as_str()), ("decision", "project"));
    assert!(comment.is_some() && comment != Some(question));
    assert_eq!(source, Some(issue));
}

async fn count(w: &World) -> i64 {
    sqlx::query_scalar("select count(*) from memories")
        .fetch_one(&w.engine.db.pool)
        .await
        .unwrap()
}

async fn answer(w: &World, issue: Uuid, question: &str, reply: &str) {
    w.engine
        .comment(
            issue,
            hulahoop_core::AuthorType::Agent,
            None,
            question,
            true,
        )
        .await
        .unwrap();
    w.engine
        .move_to(issue, hulahoop_core::IssueStatus::Blocked)
        .await
        .unwrap();
    w.engine.resume_issue(issue, reply).await.unwrap();
}

#[tokio::test]
async fn a_fact_never_rewrites_a_live_decision() {
    let w = world("decision-kept").await;
    let issue = task(&w, None, 1).await;
    finish(
        &w,
        issue,
        &[("workspace", "decision", "database choice", "use postgres")],
    )
    .await;
    finish(
        &w,
        issue,
        &[(
            "workspace",
            "fact",
            "database choice",
            "sqlite ships bundled",
        )],
    )
    .await;
    let kinds: Vec<(String, String)> =
        sqlx::query_as("select kind, body from memories order by created_at")
            .fetch_all(&w.engine.db.pool)
            .await
            .unwrap();
    assert_eq!(
        kinds,
        vec![
            ("decision".to_string(), "use postgres".to_string()),
            ("fact".to_string(), "sqlite ships bundled".to_string())
        ]
    );
}

#[tokio::test]
async fn an_answer_is_saved_on_one_line_without_control_characters() {
    let w = world("answer-clean").await;
    let p = project(&w, "Alpha").await;
    let issue = task(&w, Some(p), 1).await;
    answer(
        &w,
        issue,
        "Use REST\nor GraphQL?\u{1b}[31m",
        "GraphQL,\n\n  we have\ta schema",
    )
    .await;
    let (title, body): (String, String) = sqlx::query_as("select title, body from memories")
        .fetch_one(&w.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(title, "Use REST or GraphQL?[31m");
    assert_eq!(body, "GraphQL, we have a schema");
}

#[tokio::test]
async fn an_answer_on_a_task_with_no_project_saves_nothing() {
    let w = world("answer-none").await;
    let issue = task(&w, None, 1).await;
    answer(&w, issue, "Which one?", "The first").await;
    assert_eq!(count(&w).await, 0);
}

#[tokio::test]
async fn agent_and_person_scopes_resolve_to_a_name() {
    let w = world("names").await;
    let issue = task(&w, None, 1).await;
    finish(
        &w,
        issue,
        &[
            ("agent", "fact", "mine", "own note"),
            ("agent:Reviewer", "fact", "theirs", "other note"),
            ("person:Ada", "preference", "terse", "likes short summaries"),
            ("person", "fact", "nobody", "whose?"),
        ],
    )
    .await;
    let rows: Vec<(String, String, String)> =
        sqlx::query_as("select scope, scope_ref, title from memories order by created_at")
            .fetch_all(&w.engine.db.pool)
            .await
            .unwrap();
    assert_eq!(
        rows,
        vec![
            ("agent".into(), "Developer".into(), "mine".into()),
            ("agent".into(), "Reviewer".into(), "theirs".into()),
            ("person".into(), "Ada".into(), "terse".into()),
        ]
    );
}

async fn index_for(w: &World, issue: Uuid, budget: usize) -> MemoryIndex {
    let issue = IssueService::new(&w.engine.db).get(issue).await.unwrap();
    MemoryService::new(&w.engine.db)
        .index(&issue, None, "Developer", budget)
        .await
        .unwrap()
}

#[tokio::test]
async fn the_index_never_leaks_another_projects_or_agents_notes() {
    let w = world("index-scope").await;
    let (a, b) = (project(&w, "Alpha").await, project(&w, "Beta").await);
    let (ia, ib) = (task(&w, Some(a), 1).await, task(&w, Some(b), 2).await);
    finish(&w, ia, &[("project", "fact", "alpha secret", "in alpha")]).await;
    finish(
        &w,
        ib,
        &[
            ("project", "fact", "beta secret", "in beta"),
            ("agent:Reviewer", "fact", "reviewer only", "nope"),
            ("workspace", "fact", "shared", "everywhere"),
        ],
    )
    .await;
    let index = index_for(&w, ia, 1500).await;
    assert!(index.index.contains("alpha secret"));
    assert!(index.index.contains("shared"));
    assert!(!index.index.contains("beta secret"));
    assert!(!index.index.contains("reviewer only"));
    assert_eq!(index.notes.len(), 2);
    assert!(index.notes.iter().all(|n| !n.body.contains("beta")));
}

#[tokio::test]
async fn a_repo_less_task_gets_workspace_notes() {
    let w = world("index-none").await;
    let issue = task(&w, None, 1).await;
    finish(&w, issue, &[("workspace", "fact", "shared", "everywhere")]).await;
    let index = index_for(&w, issue, 1500).await;
    assert!(index.index.contains("shared"));
    assert!(index.notes[0].body.contains("everywhere"));
}

#[tokio::test]
async fn the_index_stays_within_its_budget_and_lists_only_the_notes_it_ships() {
    let w = world("index-budget").await;
    let issue = task(&w, None, 1).await;
    for i in 0..3 {
        let (t1, b1) = (format!("topic{i} unique{i}"), format!("body{i} text{i}"));
        let (t2, b2) = (format!("other{i} distinct{i}"), format!("more{i} words{i}"));
        finish(
            &w,
            issue,
            &[
                ("workspace", "fact", t1.as_str(), b1.as_str()),
                ("workspace", "fact", t2.as_str(), b2.as_str()),
            ],
        )
        .await;
    }
    assert_eq!(count(&w).await, 6);
    let budget = 40;
    let index = index_for(&w, issue, budget).await;
    assert!(estimate_tokens(&index.index) <= budget);
    let lines = index.index.lines().filter(|l| l.starts_with("- ")).count();
    assert!(lines > 0 && lines < 6);
    assert_eq!(index.notes.len(), lines);
}

#[tokio::test]
async fn a_replaced_decision_leaves_the_index_and_its_replacement_stays() {
    let w = world("index-replaced").await;
    let issue = task(&w, None, 1).await;
    finish(
        &w,
        issue,
        &[("workspace", "decision", "database choice", "use postgres")],
    )
    .await;
    finish(
        &w,
        issue,
        &[("workspace", "decision", "database choice", "use sqlite")],
    )
    .await;
    let index = index_for(&w, issue, 1500).await;
    assert_eq!(index.notes.len(), 1);
    assert!(index.notes[0].body.contains("use sqlite"));
}

#[tokio::test]
async fn listed_notes_count_as_used() {
    let w = world("index-used").await;
    let issue = task(&w, None, 1).await;
    finish(&w, issue, &[("workspace", "fact", "shared", "everywhere")]).await;
    let index = index_for(&w, issue, 1500).await;
    MemoryService::new(&w.engine.db)
        .record_use(&index)
        .await
        .unwrap();
    let uses: i64 = sqlx::query_scalar("select use_count from memories")
        .fetch_one(&w.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(uses, 1);
}

#[tokio::test]
async fn the_full_text_index_follows_the_notes() {
    let w = world("fts").await;
    let issue = task(&w, None, 1).await;
    finish(
        &w,
        issue,
        &[("workspace", "gotcha", "envrc blocked", "run via direnv")],
    )
    .await;
    let hits: i64 = sqlx::query_scalar(
        "select count(*) from memories_fts where memories_fts match '\"envrc\" OR \"nothing\"'",
    )
    .fetch_one(&w.engine.db.pool)
    .await
    .unwrap();
    assert_eq!(hits, 1);
}

/// Starts `count` runs on `issue` after the notes were saved, which is what
/// makes a note idle.
async fn idle_runs(w: &World, issue: Uuid, count: i64) {
    for _ in 0..count {
        sqlx::query("insert into runs (id, issue_id, agent_id, status, attempt, base_bookmark, prompt_revision, artifact_dir, created_at) values (?,?,?,'succeeded',1,'main','x','x',?)")
                .bind(Uuid::now_v7()).bind(issue).bind(w.developer)
                .bind(Utc::now() - chrono::Duration::days(1)).execute(&w.engine.db.pool).await.unwrap();
    }
}

#[tokio::test]
async fn a_note_idle_past_the_stale_mark_sinks_and_past_the_archive_mark_is_archived() {
    let w = world("tail").await;
    let issue = task(&w, None, 1).await;
    finish(
        &w,
        issue,
        &[("workspace", "fact", "old lesson", "from long ago")],
    )
    .await;
    sqlx::query("update memories set created_at = ?")
        .bind((Utc::now() - chrono::Duration::days(2)).to_rfc3339())
        .execute(&w.engine.db.pool)
        .await
        .unwrap();
    let busy = task(&w, None, 2).await;
    idle_runs(&w, busy, MEMORY_STALE_RUNS).await;
    finish(
        &w,
        issue,
        &[("workspace", "fact", "fresh lesson", "just learned")],
    )
    .await;
    let index = index_for(&w, issue, 1500).await;
    assert!(index.expired.is_empty());
    let (fresh, old) = (
        index.index.find("fresh lesson").unwrap(),
        index.index.find("old lesson").unwrap(),
    );
    assert!(fresh < old, "the idle note comes last");

    idle_runs(&w, busy, MEMORY_ARCHIVE_RUNS).await;
    let index = index_for(&w, issue, 1500).await;
    assert_eq!(index.expired.len(), 1);
    assert_eq!(index.notes.len(), 1);
    MemoryService::new(&w.engine.db)
        .record_use(&index)
        .await
        .unwrap();
    let archived: i64 =
        sqlx::query_scalar("select count(*) from memories where archived_at is not null")
            .fetch_one(&w.engine.db.pool)
            .await
            .unwrap();
    assert_eq!(archived, 1);
}

#[tokio::test]
async fn reading_the_index_changes_nothing_until_a_claim_records_it() {
    let w = world("tail").await;
    let issue = task(&w, None, 1).await;
    finish(&w, issue, &[("workspace", "fact", "shared", "everywhere")]).await;
    for _ in 0..2 {
        index_for(&w, issue, 1500).await;
    }
    let uses = || async {
        sqlx::query_scalar::<_, i64>("select use_count from memories")
            .fetch_one(&w.engine.db.pool)
            .await
            .unwrap()
    };
    assert_eq!(uses().await, 0);
    let index = index_for(&w, issue, 1500).await;
    MemoryService::new(&w.engine.db)
        .record_use(&index)
        .await
        .unwrap();
    assert_eq!(uses().await, 1);
}

#[tokio::test]
async fn matches_ignore_other_workspaces() {
    let w = world("tail").await;
    let issue = task(&w, None, 1).await;
    let other = Uuid::now_v7();
    sqlx::query(
        "insert into workspaces (id, name, slug, created_at) values (?, 'Other', 'other', ?)",
    )
    .bind(other)
    .bind(Utc::now())
    .execute(&w.engine.db.pool)
    .await
    .unwrap();
    for i in 0..MATCH_LIMIT + 5 {
        MemoryService::new(&w.engine.db)
            .save(&NewMemory {
                workspace_id: other,
                scope: "workspace".into(),
                scope_ref: String::new(),
                kind: "fact".into(),
                title: format!("task{i} alpha{i} marker{i}"),
                body: format!("task body{i} beta{i}"),
                source_issue_id: None,
                source_run_id: None,
                source_comment_id: None,
                author: "x".into(),
                private_to: None,
            })
            .await
            .unwrap();
    }
    finish(&w, issue, &[("workspace", "fact", "task notes", "mine")]).await;
    let issue = IssueService::new(&w.engine.db).get(issue).await.unwrap();
    assert_eq!(
        MemoryService::new(&w.engine.db)
            .matching_rows(&issue)
            .await
            .unwrap()
            .len(),
        1
    );
}

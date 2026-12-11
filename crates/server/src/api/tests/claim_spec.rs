use super::build_run_spec;
use crate::db::Db;
use crate::engine::Engine;
use crate::model::Run;
use crate::services::{ArtifactService, SkillService};
use chrono::{Duration, Utc};
use hulahoop_core::contract;
use std::path;
use std::path::PathBuf;
use std::{env, fs};
use uuid::Uuid;

/// The runner writes skill files from the claim spec, not from input.json:
/// a skill missing there is advertised in the prompt but absent on disk.
#[tokio::test]
async fn claim_spec_carries_the_agent_skills() {
    let directory = env::temp_dir().join(format!("hulahoop-claim-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, repo, agent, issue, run_id) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    let now = Utc::now() - Duration::seconds(3);
    sqlx::query(
        "insert into projects (id, workspace_id, name, created_at) values (?,?, 'Claim',?)",
    )
    .bind(project)
    .bind(workspace)
    .bind(now)
    .execute(&db.pool)
    .await
    .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?, 'repo','/tmp/repo','1',?)")
            .bind(repo).bind(project).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?, 'builder','pi','opencode-go/model-x',?,?)")
            .bind(agent).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,?,?, 'CLM-1',1,'Task','in_progress',?,?)")
            .bind(issue).bind(workspace).bind(project).bind(repo)
            .bind(now).bind(now).execute(&db.pool).await.unwrap();
    let artifacts = directory.join("claim-artifacts");
    fs::create_dir_all(&artifacts).unwrap();
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,?,1,'main','prompt',?,'running','opencode-go/model-x',?)")
            .bind(run_id).bind(issue).bind(repo).bind(agent)
            .bind(artifacts.to_string_lossy().to_string()).bind(now)
            .execute(&db.pool).await.unwrap();

    let engine = Engine::new(db);
    engine.set_agent_key("opencode-go", "k").await.unwrap();
    let skill = SkillService::new(&engine.db)
        .create(
            workspace,
            "hulahoop-context",
            "Read at the start of every run.",
            "# Hulahoop context\nThe product's objects, explained.",
        )
        .await
        .unwrap();
    SkillService::new(&engine.db)
        .set_for_agent(agent, &[skill.id])
        .await
        .unwrap();

    let run: Run = sqlx::query_as("select * from runs where id = ?")
        .bind(run_id)
        .fetch_one(&engine.db.pool)
        .await
        .unwrap();
    let spec = build_run_spec(&engine, &run).await.unwrap();

    assert_eq!(spec["issue"]["title"], "Task");
    assert!(spec["github_token"].is_null());
    let skills = spec["skills"].as_array().expect("claim spec names skills");
    assert_eq!(skills.len(), 1);
    assert_eq!(skills[0]["name"], "hulahoop-context");
    assert!(skills[0]["body"]
        .as_str()
        .unwrap()
        .contains("Hulahoop context"));

    let _ = fs::remove_dir_all(directory);
}

/// A turn reads the task's files and what people said since the last turn
/// started; older comments and agent comments stay out of its input.
#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "longer than the limit when it was set; split it"
)]
async fn run_input_carries_files_and_recent_comments() {
    let directory = env::temp_dir().join(format!("hulahoop-input-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, repo, agent, issue, previous, run_id) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    let now = Utc::now() - Duration::minutes(10);
    sqlx::query(
        "insert into projects (id, workspace_id, name, created_at) values (?,?, 'Input',?)",
    )
    .bind(project)
    .bind(workspace)
    .bind(now)
    .execute(&db.pool)
    .await
    .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?, 'repo','/tmp/repo','1',?)")
            .bind(repo).bind(project).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?, 'builder','pi','opencode-go/model-x',?,?)")
            .bind(agent).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,?,?, 'INP-1',1,'Task','in_progress',?,?)")
            .bind(issue).bind(workspace).bind(project).bind(repo)
            .bind(now).bind(now).execute(&db.pool).await.unwrap();
    let artifacts = directory.join("input-artifacts");
    fs::create_dir_all(&artifacts).unwrap();
    let started = now + Duration::minutes(2);
    for (id, status, started_at) in [
        (previous, "succeeded", Some(started)),
        (run_id, "running", None),
    ] {
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at, started_at) values (?,?,?,?,1,'main','prompt',?,?,'opencode-go/model-x',?,?)")
                .bind(id).bind(issue).bind(repo).bind(agent)
                .bind(artifacts.to_string_lossy().to_string()).bind(status).bind(now).bind(started_at)
                .execute(&db.pool).await.unwrap();
    }
    for (minute, author_type, author_id, body) in [
        (1, "human", None, "before the last turn"),
        (3, "human", None, "use the staging config"),
        (4, "agent", Some(agent.to_string()), "I did the thing"),
        (
            5,
            "server",
            Some("lumi".to_string()),
            "Lumi says: check the logs",
        ),
    ] {
        sqlx::query("insert into comments (id, issue_id, author_type, author_id, body, pinned, created_at) values (?,?,?,?,?,0,?)")
                .bind(Uuid::now_v7()).bind(issue).bind(author_type).bind(author_id).bind(body)
                .bind((now + Duration::minutes(minute)).to_rfc3339())
                .execute(&db.pool).await.unwrap();
    }

    let engine = Engine::new(db);
    engine.set_agent_key("opencode-go", "k").await.unwrap();
    let file = ArtifactService::new(&engine.db)
        .store(
            workspace,
            Some(project),
            None,
            Some(issue),
            "Spec".into(),
            "spec.md".into(),
            None,
            b"# Spec",
        )
        .await
        .unwrap();
    // What the project keeps: a file, and a document with text of its own.
    // Another project's artifact is nobody's business here.
    let prototype = ArtifactService::new(&engine.db)
        .store(
            workspace,
            Some(project),
            None,
            None,
            "Prototype".into(),
            "prototype.zip".into(),
            None,
            b"zip bytes",
        )
        .await
        .unwrap();
    // A document is text on its row and holds no file.
    sqlx::query("insert into artifacts (id, workspace_id, project_id, title, artifact_type, content, created_at, updated_at) values (?,?,?, 'Notes','notes','# Notes',?,?)")
            .bind(Uuid::now_v7()).bind(workspace).bind(project)
            .bind(now + Duration::minutes(30)).bind(now + Duration::minutes(30))
            .execute(&engine.db.pool).await.unwrap();
    let elsewhere = Uuid::now_v7();
    sqlx::query(
        "insert into projects (id, workspace_id, name, created_at) values (?,?, 'Elsewhere',?)",
    )
    .bind(elsewhere)
    .bind(workspace)
    .bind(now)
    .execute(&engine.db.pool)
    .await
    .unwrap();
    let foreign = ArtifactService::new(&engine.db)
        .store(
            workspace,
            Some(elsewhere),
            None,
            None,
            "Theirs".into(),
            "theirs.md".into(),
            None,
            b"theirs",
        )
        .await
        .unwrap();
    let run: Run = sqlx::query_as("select * from runs where id = ?")
        .bind(run_id)
        .fetch_one(&engine.db.pool)
        .await
        .unwrap();
    let claim = build_run_spec(&engine, &run).await.unwrap();
    let input: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(artifacts.join("input.json")).unwrap()).unwrap();

    let files = input["files"].as_array().unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0]["filename"], "spec.md");
    let path = PathBuf::from(files[0]["path"].as_str().unwrap());
    assert_eq!(path, stored_path(&engine, file.id).await);
    assert_eq!(fs::read_to_string(&path).unwrap(), "# Spec");

    // The project's artifacts come beside the task's files, and not the
    // task's own file a second time.
    let project_files = input["project_files"].as_array().unwrap();
    let named: Vec<&str> = project_files
        .iter()
        .map(|file| file["title"].as_str().unwrap())
        .collect();
    assert_eq!(named, ["Prototype", "Notes"]);
    let prototype_path = stored_path(&engine, prototype.id).await;
    assert_eq!(
        project_files[0]["path"].as_str().unwrap(),
        prototype_path.to_str().unwrap()
    );
    // The document's text is a file in the run's own directory.
    let notes_path = PathBuf::from(project_files[1]["path"].as_str().unwrap());
    assert!(notes_path.starts_with(&artifacts), "{notes_path:?}");
    assert_eq!(fs::read_to_string(&notes_path).unwrap(), "# Notes");

    // The runner is told which files in the artifact store to show the
    // sandbox: the task's and its project's, by name, and no others.
    let shown: Vec<&str> = claim["reference_files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|path| path.as_str().unwrap())
        .collect();
    assert_eq!(
        shown,
        [path.to_str().unwrap(), prototype_path.to_str().unwrap()]
    );
    assert!(!shown.contains(&stored_path(&engine, foreign.id).await.to_str().unwrap()));

    let comments: Vec<(String, String)> = input["comments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["author"].as_str().unwrap().to_string(),
                c["body"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        comments,
        vec![
            ("you".to_string(), "use the staging config".to_string()),
            ("Lumi".to_string(), "Lumi says: check the logs".to_string()),
        ]
    );

    let _ = fs::remove_dir_all(directory);
}

/// A task with no project has no repository: its claim spec names no
/// repository, no clone and no checkout to make, points the runner at a
/// scratch directory, and still carries the agent's skills and a prompt
/// that says where the work goes.
#[tokio::test]
async fn a_repo_less_claim_spec_names_no_repository() {
    let directory = env::temp_dir().join(format!("hulahoop-claim-scratch-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (agent, issue, run_id) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now() - Duration::seconds(3);
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?, 'writer','pi','opencode-go/model-x',?,?)")
            .bind(agent).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,null,null, 'TSK-1',1,'Task','in_progress',?,?)")
            .bind(issue).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    let artifacts = directory.join("scratch-artifacts");
    fs::create_dir_all(&artifacts).unwrap();
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,null,?,1,'','prompt',?,'running','opencode-go/model-x',?)")
            .bind(run_id).bind(issue).bind(agent)
            .bind(artifacts.to_string_lossy().to_string()).bind(now)
            .execute(&db.pool).await.unwrap();

    let engine = Engine::new(db);
    engine.set_agent_key("opencode-go", "k").await.unwrap();
    let skill = SkillService::new(&engine.db)
        .create(
            workspace,
            "report-style",
            "How reports read.",
            "# Report style\nShort sentences.",
        )
        .await
        .unwrap();
    SkillService::new(&engine.db)
        .set_for_agent(agent, &[skill.id])
        .await
        .unwrap();

    let run: Run = sqlx::query_as("select * from runs where id = ?")
        .bind(run_id)
        .fetch_one(&engine.db.pool)
        .await
        .unwrap();
    let spec = build_run_spec(&engine, &run).await.unwrap();

    assert_eq!(spec["checkout"], "none");
    for key in ["repo_path", "clone_url", "clone_token", "repo_id", "vcs"] {
        assert!(spec[key].is_null(), "{key} should be null: {}", spec[key]);
    }
    assert_eq!(
        spec["checkout_path"].as_str().unwrap(),
        contract::scratch_dir(&engine.db.data_dir, &run_id).to_string_lossy()
    );
    let skills = spec["skills"].as_array().expect("claim spec names skills");
    assert!(skills.iter().any(|s| s["name"] == "report-style"));
    assert!(spec["prompt"]
        .as_str()
        .unwrap()
        .contains("This task has no repository"));

    let input: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(spec["input_path"].as_str().unwrap()).unwrap())
            .unwrap();
    assert!(input["repo"].is_null(), "{}", input["repo"]);

    let _ = fs::remove_dir_all(directory);
}

/// A claim records which credential the run used and how it bills, once:
/// a later claim of the same run keeps what the first one wrote.
#[tokio::test]
async fn a_claim_records_the_credential_the_run_used() {
    let directory = env::temp_dir().join(format!("hulahoop-claim-credential-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let now = Utc::now() - Duration::seconds(3);
    let mut runs = Vec::new();
    for (number, adapter, model) in [
        (1, "pi", "anthropic/claude-sonnet-4-5"),
        (2, "claude_code", "sonnet"),
    ] {
        let (agent, issue, run) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,null,null,?,?,'Task','in_progress',?,?)")
                .bind(issue).bind(workspace).bind(format!("TSK-{number}")).bind(number).bind(now).bind(now)
                .execute(&db.pool).await.unwrap();
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,?,?,?,?)")
                .bind(agent).bind(workspace).bind(model).bind(adapter).bind(model).bind(now).bind(now)
                .execute(&db.pool).await.unwrap();
        let artifacts = directory.join(run.to_string());
        fs::create_dir_all(&artifacts).unwrap();
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,null,?,1,'','prompt',?,'running',?,?)")
                .bind(run).bind(issue).bind(agent)
                .bind(artifacts.to_string_lossy().to_string()).bind(model).bind(now)
                .execute(&db.pool).await.unwrap();
        runs.push(run);
    }
    let engine = Engine::new(db);

    let claim = |run_id: Uuid| {
        let engine = &engine;
        async move {
            let run: Run = sqlx::query_as("select * from runs where id = ?")
                .bind(run_id)
                .fetch_one(&engine.db.pool)
                .await
                .unwrap();
            let spec = build_run_spec(engine, &run).await.unwrap();
            let run: Run = sqlx::query_as("select * from runs where id = ?")
                .bind(run_id)
                .fetch_one(&engine.db.pool)
                .await
                .unwrap();
            (spec, run)
        }
    };
    // Claude Code with nothing stored runs on the host's own login.
    let (_, run) = claim(runs[1]).await;
    assert_eq!(run.credential_source.as_deref(), Some("host login"));
    assert_eq!(run.billing_source.as_deref(), Some("unknown"));

    engine
        .set_agent_key("claude-api", "sk-ant-api03-a-test-key")
        .await
        .unwrap();
    let (spec, run) = claim(runs[0]).await;
    assert_eq!(run.credential_source.as_deref(), Some("Claude API key"));
    assert_eq!(run.connector_id.as_deref(), Some("claude-api"));
    assert_eq!(run.billing_source.as_deref(), Some("api"));
    assert!(spec["credential"]["files"]
        .as_array()
        .is_some_and(|files| !files.is_empty()));
    let (_, again) = claim(runs[0]).await;
    assert_eq!(again.credential_source, run.credential_source);

    let _ = fs::remove_dir_all(directory);
}

/// A rework's parent is the reviewer's run, which wrote the review but
/// published nothing: the spec carries that review as the handover.
#[tokio::test]
async fn a_rework_reads_the_review_its_parent_wrote() {
    let directory = env::temp_dir().join(format!("hulahoop-claim-rework-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (agent, issue, head, review, rework) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    let now = Utc::now() - Duration::seconds(3);
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?, 'Developer','pi','opencode-go/model-x',?,?)")
            .bind(agent).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,null,null, 'TSK-1',1,'Task','in_progress',?,?)")
            .bind(issue).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    let artifacts = directory.join("rework-artifacts");
    fs::create_dir_all(&artifacts).unwrap();
    for (id, parent, status) in [
        (head, None, "succeeded"),
        (review, None, "succeeded"),
        (rework, Some(review), "running"),
    ] {
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, parent_run_id, created_at) values (?,?,null,?,1,'','prompt',?,?,'opencode-go/model-x',?,?)")
                .bind(id).bind(issue).bind(agent)
                .bind(artifacts.to_string_lossy().to_string()).bind(status).bind(parent).bind(now)
                .execute(&db.pool).await.unwrap();
    }
    sqlx::query("insert into reviews (id, issue_id, reviewed_run_id, reviewer_run_id, verdict, body, created_at) values (?,?,?,?,'changes_requested','Fix the target date field.',?)")
            .bind(Uuid::now_v7()).bind(issue).bind(head).bind(review).bind(now)
            .execute(&db.pool).await.unwrap();

    let engine = Engine::new(db);
    engine.set_agent_key("opencode-go", "k").await.unwrap();
    let run: Run = sqlx::query_as("select * from runs where id = ?")
        .bind(rework)
        .fetch_one(&engine.db.pool)
        .await
        .unwrap();
    let spec = build_run_spec(&engine, &run).await.unwrap();
    let input: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(spec["input_path"].as_str().unwrap()).unwrap())
            .unwrap();
    assert_eq!(input["parent"]["verdict"], "changes_requested");
    assert_eq!(input["parent"]["body"], "Fix the target date field.");

    let _ = fs::remove_dir_all(directory);
}

/// A reviewer's input carries its own earlier review and the handover that
/// answers it, keyed by agent identity; a first review, or another agent's,
/// has none.
#[tokio::test]
async fn a_second_review_carries_the_first_review_and_its_handover() {
    let directory = env::temp_dir().join(format!("hulahoop-prev-review-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (dev, rev, other, issue) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    let t0 = Utc::now() - Duration::seconds(60);
    let at = |n: i64| t0 + Duration::seconds(n);
    for (id, name) in [(dev, "Dev"), (rev, "Checker"), (other, "Second opinion")] {
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','opencode-go/model-x',?,?)")
                .bind(id).bind(workspace).bind(name).bind(t0).bind(t0).execute(&db.pool).await.unwrap();
    }
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,null,null, 'TSK-1',1,'Task','in_review',?,?)")
            .bind(issue).bind(workspace).bind(t0).bind(t0).execute(&db.pool).await.unwrap();
    let artifacts = directory.join("artifacts");
    fs::create_dir_all(&artifacts).unwrap();
    let (work, first, rework, second, third, outsider) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    for (id, agent, status, summary, n) in [
        (work, dev, "succeeded", Some("First draft."), 1),
        (first, rev, "succeeded", None, 2),
        (rework, dev, "succeeded", Some("Fixed the date field."), 3),
        (second, rev, "failed", None, 4),
        (third, rev, "failed", None, 0),
        (outsider, other, "failed", None, 5),
    ] {
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, summary, created_at) values (?,?,null,?,1,'','prompt',?,?,'opencode-go/model-x',?,?)")
                .bind(id).bind(issue).bind(agent)
                .bind(artifacts.to_string_lossy().to_string()).bind(status).bind(summary).bind(at(n))
                .execute(&db.pool).await.unwrap();
    }
    sqlx::query("insert into reviews (id, issue_id, reviewed_run_id, reviewer_run_id, verdict, body, created_at) values (?,?,?,?,'changes_requested','Blocking: the date field is missing.',?)")
            .bind(Uuid::now_v7()).bind(issue).bind(work).bind(first).bind(at(2))
            .execute(&db.pool).await.unwrap();

    let engine = Engine::new(db);
    engine.set_agent_key("opencode-go", "k").await.unwrap();
    let input_of = |id: Uuid| {
        let engine = &engine;
        async move {
            let run: Run = sqlx::query_as("select * from runs where id = ?")
                .bind(id)
                .fetch_one(&engine.db.pool)
                .await
                .unwrap();
            let spec = build_run_spec(engine, &run).await.unwrap();
            serde_json::from_str::<serde_json::Value>(
                &fs::read_to_string(spec["input_path"].as_str().unwrap()).unwrap(),
            )
            .unwrap()
        }
    };

    // A first review has nothing earlier (the `third` run predates the
    // review, so it stands for a reviewer that never reviewed before).
    let input = input_of(third).await;
    assert!(input["previous_review"].is_null(), "{input}");

    // The same agent, a second time, reads its review and the answer.
    let input = input_of(second).await;
    let previous = &input["previous_review"];
    assert_eq!(previous["verdict"], "changes_requested");
    assert_eq!(previous["body"], "Blocking: the date field is missing.");
    assert_eq!(previous["handover"], "Fixed the date field.");

    // Another agent on the same issue does not inherit it.
    let input = input_of(outsider).await;
    assert!(input["previous_review"].is_null(), "{input}");

    let _ = fs::remove_dir_all(directory);
}

/// A repo-less task with a planner, a test author and a developer, and the
/// developer's run ready to claim. Returns what a test needs.
pub(super) async fn plan_fixture(tag: &str) -> (PathBuf, Engine, Uuid, Uuid, Uuid, PathBuf) {
    let directory = env::temp_dir().join(format!("hulahoop-plan-{tag}-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (agent, issue, planner, author, developer) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    let now = Utc::now() - Duration::minutes(10);
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?, 'builder','pi','opencode-go/model-x',?,?)")
            .bind(agent).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,null,null, 'PLN-1',1,'Task','in_progress',?,?)")
            .bind(issue).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    let artifacts = directory.join("plan-artifacts");
    fs::create_dir_all(&artifacts).unwrap();
    for (minute, id, status) in [
        (1, planner, "succeeded"),
        (3, author, "succeeded"),
        (5, developer, "running"),
    ] {
        let started = now + Duration::minutes(minute);
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at, started_at) values (?,?,null,?,1,'','prompt',?,?,'opencode-go/model-x',?,?)")
                .bind(id).bind(issue).bind(agent)
                .bind(artifacts.to_string_lossy().to_string()).bind(status).bind(now).bind(started)
                .execute(&db.pool).await.unwrap();
    }
    let engine = Engine::new(db);
    engine.set_agent_key("opencode-go", "k").await.unwrap();
    (directory, engine, workspace, issue, developer, artifacts)
}

/// Claim the run and read the `input.json` it was handed.
pub(super) async fn input_of(
    engine: &Engine,
    run_id: Uuid,
    artifacts: &path::Path,
) -> serde_json::Value {
    let run: Run = sqlx::query_as("select * from runs where id = ?")
        .bind(run_id)
        .fetch_one(&engine.db.pool)
        .await
        .unwrap();
    build_run_spec(engine, &run).await.unwrap();
    serde_json::from_str(&fs::read_to_string(artifacts.join("input.json")).unwrap()).unwrap()
}

/// The plan reaches a turn two turns after the planner, whole, with its
/// title, author and update time; a person's edit is what the next turn gets.
#[tokio::test]
async fn run_input_carries_the_whole_plan_and_its_edits() {
    let (directory, engine, workspace, issue, developer, artifacts) = plan_fixture("input").await;
    let plan = format!(
        "# Plan\n\n{}",
        "Use Argon2id via password-auth. ".repeat(4_000)
    );
    assert!(plan.len() > 100_000);
    let artifact = ArtifactService::new(&engine.db)
        .create_document(
            workspace,
            "Plan".into(),
            "plan".into(),
            plan.clone(),
            Some(issue),
            None,
            "Architect".into(),
            true,
        )
        .await
        .unwrap();

    let input = input_of(&engine, developer, &artifacts).await;
    assert_eq!(input["plan"]["content"].as_str().unwrap(), plan, "uncut");
    assert_eq!(input["plan"]["title"], "Plan");
    assert_eq!(input["plan"]["author"], "Architect");
    assert_eq!(input["plan"]["id"], artifact.id.to_string());
    assert!(input["plan"]["updated_at"]
        .as_str()
        .is_some_and(|t| !t.is_empty()));

    ArtifactService::new(&engine.db)
        .update(artifact.id, None, None, Some("# Plan\n\nUse ring.".into()))
        .await
        .unwrap();
    let input = input_of(&engine, developer, &artifacts).await;
    assert_eq!(input["plan"]["content"], "# Plan\n\nUse ring.");

    let _ = fs::remove_dir_all(directory);
}

/// A plan a person cleared is not delivered as a binding, empty plan.
#[tokio::test]
async fn run_input_has_no_plan_when_it_was_cleared() {
    let (directory, engine, workspace, issue, developer, artifacts) = plan_fixture("blank").await;
    let plan = ArtifactService::new(&engine.db)
        .create_document(
            workspace,
            "Plan".into(),
            "plan".into(),
            "A plan.".into(),
            Some(issue),
            None,
            "Architect".into(),
            true,
        )
        .await
        .unwrap();
    ArtifactService::new(&engine.db)
        .update(plan.id, None, None, Some("  ".into()))
        .await
        .unwrap();
    let input = input_of(&engine, developer, &artifacts).await;
    assert!(input["plan"].is_null());

    let _ = fs::remove_dir_all(directory);
}

/// A task with no plan has no `plan` section, and other document types are not mistaken for one.
#[tokio::test]
async fn run_input_has_no_plan_when_the_task_has_none() {
    let (directory, engine, workspace, issue, developer, artifacts) = plan_fixture("none").await;
    ArtifactService::new(&engine.db)
        .create_document(
            workspace,
            "Notes".into(),
            "notes".into(),
            "not a plan".into(),
            Some(issue),
            None,
            "someone".into(),
            false,
        )
        .await
        .unwrap();
    let input = input_of(&engine, developer, &artifacts).await;
    assert!(input["plan"].is_null());

    let _ = fs::remove_dir_all(directory);
}

/// The sandbox switch travels in every spec (Done-when 5): on by default,
/// `"off"` when the server was started with the sandbox off, and the run
/// row records it at spec time.
#[tokio::test]
async fn the_spec_carries_the_sandbox_switch_and_the_run_row_records_it() {
    let directory = env::temp_dir().join(format!("hulahoop-claim-sandbox-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (agent, issue, run_id) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now() - Duration::seconds(3);
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?, 'writer','pi','opencode-go/model-x',?,?)")
            .bind(agent).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,null,null, 'TSK-1',1,'Task','in_progress',?,?)")
            .bind(issue).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    let artifacts = directory.join("scratch-artifacts");
    fs::create_dir_all(&artifacts).unwrap();
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,null,?,1,'','prompt',?,'running','opencode-go/model-x',?)")
            .bind(run_id).bind(issue).bind(agent)
            .bind(artifacts.to_string_lossy().to_string()).bind(now)
            .execute(&db.pool).await.unwrap();
    let mut engine = Engine::new(db);
    engine.set_agent_key("opencode-go", "k").await.unwrap();
    let load = |engine: &Engine| {
        let pool = engine.db.pool.clone();
        async move {
            sqlx::query_as::<_, Run>("select * from runs where id = ?")
                .bind(run_id)
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };

    assert!(engine.agent_sandbox, "the sandbox is on by default");
    let run = load(&engine).await;
    let spec = build_run_spec(&engine, &run).await.unwrap();
    assert_eq!(spec["sandbox"], "on");
    assert_eq!(load(&engine).await.sandbox, "on");

    engine.agent_sandbox = false;
    let spec = build_run_spec(&engine, &run).await.unwrap();
    assert_eq!(spec["sandbox"], "off");
    assert_eq!(load(&engine).await.sandbox, "off");
}

/// Where the artifact store keeps the file `store` wrote, which shares its artifact's id.
async fn stored_path(engine: &Engine, id: Uuid) -> PathBuf {
    let artifacts = ArtifactService::new(&engine.db);
    artifacts.file_path(&artifacts.file(id).await.unwrap())
}

/// The runner compares GitHub's copy of the pull request's branch with the
/// head a turn starts from, so the spec names the branch, or `null` when
/// the task has no pull request yet.
#[tokio::test]
async fn the_spec_names_the_pull_request_s_branch_or_null() {
    let (directory, engine, _, issue, developer, _) = plan_fixture("pr-branch").await;
    let run: Run = sqlx::query_as("select * from runs where id = ?")
        .bind(developer)
        .fetch_one(&engine.db.pool)
        .await
        .unwrap();

    let spec = build_run_spec(&engine, &run).await.unwrap();
    assert!(
        spec.get("pr_branch").is_some_and(|v| v.is_null()),
        "pr_branch: {:?}",
        spec.get("pr_branch")
    );

    sqlx::query("update issues set pr_branch = 'pln-1-task' where id = ?")
        .bind(issue)
        .execute(&engine.db.pool)
        .await
        .unwrap();
    let spec = build_run_spec(&engine, &run).await.unwrap();
    assert_eq!(spec["pr_branch"], "pln-1-task");

    let _ = fs::remove_dir_all(directory);
}

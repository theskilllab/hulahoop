use super::Engine;
use crate::db::Db;
use crate::services::IssueService;
use chrono::{Duration, Utc};
use std::path::PathBuf;
use std::{env, fs};
use uuid::Uuid;

const DOC: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: To do\n\n## To do\n\nUsers: human\n\nNext: In progress\n\n## In progress\n\nUsers: @Developer, @Reviewer\n\nNext: In progress - @Reviewer asks @Developer to work on it again\n\nNext: In review\n\n## Blocked\n\nUsers: human\n\nNext: In progress\n\n## In review\n\nUsers: human\n\nNext: Done\n\n## Done\n\nUsers: human\n\nNext: none\n";

/// The turn limit blocks the task with its reason pinned, so the task says why
/// it stopped. Resuming it needs no answer, sends it back where it was with a
/// fresh count of turns for the same agents, and leaves no pin for the next
/// run to read as a question.
#[tokio::test]
async fn a_task_stopped_at_the_turn_limit_resumes_with_a_fresh_count() {
    let directory = env::temp_dir().join(format!("hulahoop-limit-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, repo, issue) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now() - Duration::seconds(30);
    sqlx::query(
        "insert into projects (id, workspace_id, name, created_at) values (?,?, 'Limit',?)",
    )
    .bind(project)
    .bind(workspace)
    .bind(now)
    .execute(&db.pool)
    .await
    .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at, onboarded_at) values (?,?, 'repo','/tmp/repo','1',?, '2026-01-01T00:00:00Z')")
            .bind(repo).bind(project).bind(now).execute(&db.pool).await.unwrap();
    for name in ["Developer", "Reviewer"] {
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','model-x',?,?)")
                .bind(Uuid::now_v7()).bind(workspace).bind(name).bind(now).bind(now).execute(&db.pool).await.unwrap();
    }
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, turn_queue, turn_served, turns_used, created_at, updated_at) values (?,?,?,?, 'LIM-1',1,'Task','in_progress','[\"Developer\",\"Reviewer\"]','[]',6,?,?)")
            .bind(issue).bind(workspace).bind(project).bind(repo).bind(now).bind(now)
            .execute(&db.pool).await.unwrap();
    let engine = Engine::new(db);
    engine.set_workflow(workspace, DOC).await.unwrap();

    let task = IssueService::new(&engine.db).get(issue).await.unwrap();
    engine.dispatch_if_agent_owns(&task).await.unwrap();
    let blocked = IssueService::new(&engine.db).get(issue).await.unwrap();
    assert_eq!(blocked.status, "blocked");
    let reason: String = sqlx::query_scalar("select body from comments where id = ?")
        .bind(blocked.pinned_comment_id.expect("the reason is pinned"))
        .fetch_one(&engine.db.pool)
        .await
        .unwrap();
    assert!(reason.contains("`Turns: 6`"), "{reason}");

    let comments = |engine: &Engine| {
        let pool = engine.db.pool.clone();
        async move {
            sqlx::query_scalar::<_, i64>("select count(*) from comments where issue_id = ?")
                .bind(issue)
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };
    let before = comments(&engine).await;
    // No preflight is seeded, so the turn the resume starts is refused and
    // said in a comment; the task is back in its status all the same.
    let resumed = engine.resume_issue(issue, "  ").await.unwrap();
    assert_eq!(resumed.status, "in_progress");
    assert_eq!(resumed.turns_used, 0);
    assert_eq!(resumed.turn_queue, r#"["Developer","Reviewer"]"#);
    assert!(resumed.pinned_comment_id.is_none());
    let answers: i64 = sqlx::query_scalar(
        "select count(*) from comments where issue_id = ? and author_type = 'human'",
    )
    .bind(issue)
    .fetch_one(&engine.db.pool)
    .await
    .unwrap();
    assert_eq!(answers, 0, "an empty resume writes no answer");
    assert!(comments(&engine).await >= before);

    // An agent's question is different: it has to be answered.
    engine
        .comment(
            issue,
            hulahoop_core::AuthorType::Agent,
            None,
            "Which database?",
            true,
        )
        .await
        .unwrap();
    engine
        .move_to(issue, hulahoop_core::IssueStatus::Blocked)
        .await
        .unwrap();
    let refused = engine.resume_issue(issue, "").await.unwrap_err();
    assert!(refused.to_string().contains("answer it"), "{refused}");
    assert_eq!(
        IssueService::new(&engine.db)
            .get(issue)
            .await
            .unwrap()
            .status,
        "blocked"
    );
    let answered = engine.resume_issue(issue, "Postgres").await.unwrap();
    assert_eq!(answered.status, "in_progress");
    assert!(
        answered.pinned_comment_id.is_some(),
        "kept for the next run"
    );
}

/// The answer to a question goes to the agent that asked it. Nobody has
/// served here, so when the asker is not the next agent owed a turn (the
/// reviewer, second in the status) it is moved to the front of the queue.
#[tokio::test]
async fn an_answer_goes_to_the_agent_that_asked() {
    let directory = env::temp_dir().join(format!("hulahoop-asker-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, repo, developer, reviewer, issue) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    let now = Utc::now() - Duration::seconds(30);
    sqlx::query(
        "insert into projects (id, workspace_id, name, created_at) values (?,?, 'Asker',?)",
    )
    .bind(project)
    .bind(workspace)
    .bind(now)
    .execute(&db.pool)
    .await
    .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at, onboarded_at) values (?,?, 'repo','/tmp/repo','1',?, '2026-01-01T00:00:00Z')")
            .bind(repo).bind(project).bind(now).execute(&db.pool).await.unwrap();
    for (id, name) in [(developer, "Developer"), (reviewer, "Reviewer")] {
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','model-x',?,?)")
                .bind(id).bind(workspace).bind(name).bind(now).bind(now).execute(&db.pool).await.unwrap();
    }
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, turn_queue, turn_served, turns_used, created_at, updated_at) values (?,?,?,?, 'ASK-1',1,'Task','in_progress','[\"Developer\",\"Reviewer\"]','[]',2,?,?)")
            .bind(issue).bind(workspace).bind(project).bind(repo).bind(now).bind(now)
            .execute(&db.pool).await.unwrap();
    let mut runs = Vec::new();
    for (i, agent) in [developer, reviewer].into_iter().enumerate() {
        let run = Uuid::now_v7();
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,?,1,'main','prompt','/tmp','succeeded','model-x',?)")
                .bind(run).bind(issue).bind(repo).bind(agent)
                .bind(now + Duration::seconds(i as i64)).execute(&db.pool).await.unwrap();
        runs.push(run);
    }
    let engine = Engine::new(db);
    engine.set_workflow(workspace, DOC).await.unwrap();
    let team = engine
        .turn_agents(workspace, hulahoop_core::IssueStatus::InProgress)
        .await
        .unwrap();
    assert_eq!(team, ["Developer", "Reviewer"], "the document's order");

    // Each agent asks in turn; the queue after the answer starts with it.
    for (asking_run, expected) in [
        (runs[1], vec!["Reviewer", "Developer"]),
        (runs[0], vec!["Developer", "Reviewer"]),
    ] {
        engine
            .comment_on_run(
                issue,
                hulahoop_core::AuthorType::Agent,
                None,
                "Is a larger diff acceptable?",
                true,
                Some(asking_run),
            )
            .await
            .unwrap();
        engine
            .move_to(issue, hulahoop_core::IssueStatus::Blocked)
            .await
            .unwrap();
        // No preflight is seeded, so the turn itself does not start and the
        // queue stays as the answer left it.
        let answered = engine.resume_issue(issue, "ok for now").await.unwrap();
        assert_eq!(answered.status, "in_progress");
        let queue: Vec<String> = serde_json::from_str(&answered.turn_queue).unwrap();
        assert_eq!(queue, expected);
        assert_eq!(
            engine.next_turn_agent(&answered).await.unwrap().as_deref(),
            Some(expected[0])
        );
    }
}

/// A status that has passed between the same two agents for the configured
/// number of rounds is said out loud, once, before the turn limit blocks it.
#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "longer than the limit when it was set; split it"
)]
async fn rounds_between_two_agents_are_noticed_once() {
    let directory = env::temp_dir().join(format!("hulahoop-rounds-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, repo, developer, reviewer, issue) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    let now = Utc::now() - Duration::seconds(30);
    sqlx::query(
        "insert into projects (id, workspace_id, name, created_at) values (?,?, 'Rounds',?)",
    )
    .bind(project)
    .bind(workspace)
    .bind(now)
    .execute(&db.pool)
    .await
    .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at, onboarded_at) values (?,?, 'repo','/tmp/repo','1',?, '2026-01-01T00:00:00Z')")
            .bind(repo).bind(project).bind(now).execute(&db.pool).await.unwrap();
    for (id, name) in [(developer, "Developer"), (reviewer, "Reviewer")] {
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','model-x',?,?)")
                .bind(id).bind(workspace).bind(name).bind(now).bind(now).execute(&db.pool).await.unwrap();
    }
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, turn_queue, turn_served, turns_used, created_at, updated_at) values (?,?,?,?, 'RND-1',1,'Task','in_progress','[\"Developer\",\"Reviewer\"]','[]',3,?,?)")
            .bind(issue).bind(workspace).bind(project).bind(repo).bind(now).bind(now)
            .execute(&db.pool).await.unwrap();
    for (i, agent) in [developer, reviewer].into_iter().enumerate() {
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,?,1,'main','prompt','/tmp','succeeded','model-x',?)")
                .bind(Uuid::now_v7()).bind(issue).bind(repo).bind(agent)
                .bind(now + Duration::seconds(i as i64)).execute(&db.pool).await.unwrap();
    }

    let engine = Engine::new(db);
    let doc = DOC.replace("Turns: 6\n", "Turns: 6\n\nRounds: 2\n");
    engine.set_workflow(workspace, &doc).await.unwrap();
    let notices = |engine: &Engine| {
        let pool = engine.db.pool.clone();
        async move {
            let said: Vec<String> = sqlx::query_scalar(
                    "select body from comments where issue_id = ? and author_type = 'server' and body like '%Rounds:%'",
                )
                .bind(issue)
                .fetch_all(&pool)
                .await
                .unwrap();
            said
        }
    };

    // Three turns: below two rounds, nothing is said.
    let task = IssueService::new(&engine.db).get(issue).await.unwrap();
    // No preflight is seeded, so the turn itself is refused after the notice.
    let _ = engine.dispatch_if_agent_owns(&task).await;
    assert!(notices(&engine).await.is_empty());

    // Four turns used: two rounds, the notice names both agents and the count.
    sqlx::query("update issues set turns_used = 4 where id = ?")
        .bind(issue)
        .execute(&engine.db.pool)
        .await
        .unwrap();
    let task = IssueService::new(&engine.db).get(issue).await.unwrap();
    // No preflight is seeded, so the turn itself is refused after the notice.
    let _ = engine.dispatch_if_agent_owns(&task).await;
    let said = notices(&engine).await;
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].contains("Developer") && said[0].contains("Reviewer"),
        "{}",
        said[0]
    );
    assert!(said[0].contains("2 rounds"), "{}", said[0]);
    assert_eq!(
        IssueService::new(&engine.db)
            .get(issue)
            .await
            .unwrap()
            .status,
        "in_progress",
        "not blocking"
    );

    // The refused start spent no turn, so the next sweep meets the same
    // count and must not say it again.
    let _ = engine.dispatch_if_agent_owns(&task).await;
    assert_eq!(notices(&engine).await.len(), 1);

    // Past the threshold it does not repeat.
    sqlx::query("update issues set turns_used = 5 where id = ?")
        .bind(issue)
        .execute(&engine.db.pool)
        .await
        .unwrap();
    let task = IssueService::new(&engine.db).get(issue).await.unwrap();
    // No preflight is seeded, so the turn itself is refused after the notice.
    let _ = engine.dispatch_if_agent_owns(&task).await;
    assert_eq!(notices(&engine).await.len(), 1);

    // The same agent twice is not a back and forth: nothing is said, and
    // a single round reads as "1 round".
    sqlx::query("update runs set agent_id = ? where issue_id = ?")
        .bind(developer)
        .bind(issue)
        .execute(&engine.db.pool)
        .await
        .unwrap();
    sqlx::query("delete from comments where issue_id = ?")
        .bind(issue)
        .execute(&engine.db.pool)
        .await
        .unwrap();
    sqlx::query("update issues set turns_used = 2 where id = ?")
        .bind(issue)
        .execute(&engine.db.pool)
        .await
        .unwrap();
    engine
        .set_workflow(
            workspace,
            &DOC.replace("Turns: 6\n", "Turns: 6\n\nRounds: 1\n"),
        )
        .await
        .unwrap();
    let task = IssueService::new(&engine.db).get(issue).await.unwrap();
    let _ = engine.dispatch_if_agent_owns(&task).await;
    assert!(notices(&engine).await.is_empty());
    sqlx::query("update runs set agent_id = ? where created_at = (select max(created_at) from runs where issue_id = ?)")
            .bind(reviewer)
            .bind(issue)
            .execute(&engine.db.pool)
            .await
            .unwrap();
    let _ = engine.dispatch_if_agent_owns(&task).await;
    let said = notices(&engine).await;
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("for 1 round "), "{}", said[0]);

    let _ = fs::remove_dir_all(directory);
}

/// A review that asks for changes is the reviewer handing the task back:
/// the round starts again from the first agent the status names.
#[tokio::test]
async fn changes_requested_hands_the_task_back_to_the_first_agent() {
    let directory = env::temp_dir().join(format!("hulahoop-rework-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, repo, developer, reviewer, issue) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    let now = Utc::now() - Duration::seconds(3);
    sqlx::query(
        "insert into projects (id, workspace_id, name, created_at) values (?,?, 'Rework',?)",
    )
    .bind(project)
    .bind(workspace)
    .bind(now)
    .execute(&db.pool)
    .await
    .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at, onboarded_at) values (?,?, 'repo','/tmp/repo','1',?, '2026-01-01T00:00:00Z')")
            .bind(repo).bind(project).bind(now).execute(&db.pool).await.unwrap();
    for (id, name) in [(developer, "Developer"), (reviewer, "Reviewer")] {
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','model-x',?,?)")
                .bind(id).bind(workspace).bind(name).bind(now).bind(now).execute(&db.pool).await.unwrap();
        // A turn counts once its run starts, and a run starts only for an
        // agent that passed its probe on the repository.
        sqlx::query("insert into agent_preflight (agent_id, repo_id, ok, detail, checked_at) values (?,?,1,'ok',?)")
                .bind(id).bind(repo).bind(now).execute(&db.pool).await.unwrap();
    }
    let served = serde_json::json!([developer.to_string()]).to_string();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, turn_queue, turn_served, turns_used, created_at, updated_at) values (?,?,?,?, 'RWK-1',1,'Task','in_progress','[\"Developer\",\"Reviewer\"]',?,2,?,?)")
            .bind(issue).bind(workspace).bind(project).bind(repo).bind(served)
            .bind(now).bind(now).execute(&db.pool).await.unwrap();

    let engine = Engine::new(db);
    engine.set_workflow(workspace, DOC).await.unwrap();
    engine.hand_back_for_rework(issue).await.unwrap();

    let task = IssueService::new(&engine.db).get(issue).await.unwrap();
    assert_eq!(task.turn_served, "[]");
    assert_eq!(task.status, "in_progress");
    assert_eq!(
        engine.next_turn_agent(&task).await.unwrap().as_deref(),
        Some("Developer")
    );
    // The rework was dispatched: the turn is counted against `Turns:`.
    assert_eq!(task.turns_used, 3);

    let _ = fs::remove_dir_all(directory);
}

/// A rework that changes nothing hands the reviewer the head it already
/// judged. Nobody can take that turn, so the task goes to a person with the
/// reason instead of idling in a status agents own.
#[tokio::test]
async fn a_rework_without_changes_blocks_the_task() {
    let directory = env::temp_dir().join(format!("hulahoop-stall-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, repo, developer, reviewer, issue) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    let (head, review_run, rework) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now() - Duration::seconds(3);
    sqlx::query(
        "insert into projects (id, workspace_id, name, created_at) values (?,?, 'Stall',?)",
    )
    .bind(project)
    .bind(workspace)
    .bind(now)
    .execute(&db.pool)
    .await
    .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at, onboarded_at) values (?,?, 'repo','/tmp/repo','1',?, '2026-01-01T00:00:00Z')")
            .bind(repo).bind(project).bind(now).execute(&db.pool).await.unwrap();
    for (id, name) in [(developer, "Developer"), (reviewer, "Reviewer")] {
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','model-x',?,?)")
                .bind(id).bind(workspace).bind(name).bind(now).bind(now).execute(&db.pool).await.unwrap();
    }
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, turn_queue, turn_served, turns_used, created_at, updated_at) values (?,?,?,?, 'STL-1',1,'Task','in_progress','[\"Developer\",\"Reviewer\"]','[]',3,?,?)")
            .bind(issue).bind(workspace).bind(project).bind(repo)
            .bind(now).bind(now).execute(&db.pool).await.unwrap();
    // `complete_run` writes the diff into the artifact dir.
    let artifacts = env::temp_dir().join(format!("hulahoop-rework-{}", Uuid::now_v7()));
    for (id, agent, status, bookmark) in [
        (head, developer, "succeeded", Some("issue/x/head/1")),
        (review_run, reviewer, "succeeded", None),
        (rework, developer, "running", None),
    ] {
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, head_bookmark, created_at) values (?,?,?,?,1,'main','prompt',?,?,'model-x',?,?)")
                .bind(id).bind(issue).bind(repo).bind(agent).bind(artifacts.to_str().unwrap()).bind(status).bind(bookmark).bind(now)
                .execute(&db.pool).await.unwrap();
    }
    sqlx::query("insert into reviews (id, issue_id, reviewed_run_id, reviewer_run_id, verdict, body, created_at) values (?,?,?,?,'changes_requested','Fix the date field.',?)")
            .bind(Uuid::now_v7()).bind(issue).bind(head).bind(review_run).bind(now)
            .execute(&db.pool).await.unwrap();
    sqlx::query("update issues set current_run_id = ? where id = ?")
        .bind(head)
        .bind(issue)
        .execute(&db.pool)
        .await
        .unwrap();

    let engine = Engine::new(db);
    engine.set_workflow(workspace, DOC).await.unwrap();
    let unchanged: super::RunCompletion = serde_json::from_value(serde_json::json!({
        "status": "succeeded",
        "body": "The work was already in place.",
    }))
    .unwrap();
    super::record_turn_result(&engine, rework, Some("done"), None).await;
    engine.complete_run(rework, unchanged).await.unwrap();

    let task = IssueService::new(&engine.db).get(issue).await.unwrap();
    assert_eq!(task.status, "blocked");
    let said: String = sqlx::query_scalar(
            "select body from comments where issue_id = ? and author_type = 'server' order by created_at desc limit 1",
        )
        .bind(issue)
        .fetch_one(&engine.db.pool)
        .await
        .unwrap();
    assert!(
        said.contains("Developer finished without changing the work Reviewer already reviewed"),
        "got {said}"
    );
    assert!(said.contains("change request is still open"), "got {said}");
    assert!(
        task.pinned_comment_id.is_some(),
        "the blocked task shows why it stopped"
    );

    let _ = fs::remove_dir_all(directory);
}

/// A task in progress with a Developer and a Reviewer, the Developer's work
/// published and reviewed once, and one more run of `turn` running.
async fn reviewed_once(tag: &str, turn: &str) -> (PathBuf, Engine, Uuid, Uuid) {
    let directory = env::temp_dir().join(format!("hulahoop-{tag}-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (project, repo, developer, reviewer, issue) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    let (head, review_run, running) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now() - Duration::seconds(3);
    sqlx::query(
        "insert into projects (id, workspace_id, name, created_at) values (?,?, 'Marker',?)",
    )
    .bind(project)
    .bind(workspace)
    .bind(now)
    .execute(&db.pool)
    .await
    .unwrap();
    sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at, onboarded_at) values (?,?, 'repo','/tmp/repo','1',?, '2026-01-01T00:00:00Z')")
            .bind(repo).bind(project).bind(now).execute(&db.pool).await.unwrap();
    for (id, name) in [(developer, "Developer"), (reviewer, "Reviewer")] {
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','model-x',?,?)")
                .bind(id).bind(workspace).bind(name).bind(now).bind(now).execute(&db.pool).await.unwrap();
    }
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, turn_queue, turn_served, turns_used, created_at, updated_at) values (?,?,?,?, 'MRK-1',1,'Task','in_progress','[\"Developer\",\"Reviewer\"]','[]',2,?,?)")
            .bind(issue).bind(workspace).bind(project).bind(repo)
            .bind(now).bind(now).execute(&db.pool).await.unwrap();
    let turn_agent = if turn == "Reviewer" {
        reviewer
    } else {
        developer
    };
    for (id, agent, status, bookmark) in [
        (head, developer, "succeeded", Some("issue/x/head/1")),
        (review_run, reviewer, "succeeded", None),
        (running, turn_agent, "running", None),
    ] {
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, head_bookmark, created_at) values (?,?,?,?,1,'main','prompt',?,?,'model-x',?,?)")
                .bind(id).bind(issue).bind(repo).bind(agent)
                .bind(directory.join("runs").join(id.to_string()).to_str().unwrap())
                .bind(status).bind(bookmark).bind(now)
                .execute(&db.pool).await.unwrap();
    }
    sqlx::query("insert into reviews (id, issue_id, reviewed_run_id, reviewer_run_id, verdict, body, created_at) values (?,?,?,?,'changes_requested','Fix the date field.',?)")
            .bind(Uuid::now_v7()).bind(issue).bind(head).bind(review_run).bind(now)
            .execute(&db.pool).await.unwrap();
    sqlx::query("update issues set current_run_id = ? where id = ?")
        .bind(head)
        .bind(issue)
        .execute(&db.pool)
        .await
        .unwrap();
    let engine = Engine::new(db);
    engine.set_workflow(workspace, DOC).await.unwrap();
    (directory, engine, issue, running)
}

async fn comments(engine: &Engine, issue: Uuid) -> Vec<(String, String, bool)> {
    sqlx::query_as(
        "select author_type, body, pinned from comments where issue_id = ? order by rowid",
    )
    .bind(issue)
    .fetch_all(&engine.db.pool)
    .await
    .unwrap()
}

async fn waiting(engine: &Engine, issue: Uuid) -> i64 {
    sqlx::query_scalar(
        "select count(*) from runs where issue_id = ? and status in ('queued', 'running')",
    )
    .bind(issue)
    .fetch_one(&engine.db.pool)
    .await
    .unwrap()
}

/// The body of the comment pinned on a blocked task.
async fn pinned_note(engine: &Engine, issue: Uuid) -> String {
    let issue = IssueService::new(&engine.db).get(issue).await.unwrap();
    assert_eq!(issue.status, "blocked");
    sqlx::query_scalar("select body from comments where id = ?")
        .bind(issue.pinned_comment_id.expect("the reason is pinned"))
        .fetch_one(&engine.db.pool)
        .await
        .unwrap()
}

/// HUL-13 Reviewer attempt 4: a full review that recorded no verdict was
/// failed as "said nothing" and never posted. It is posted, and a person
/// decides.
#[tokio::test]
async fn a_review_without_a_verdict_is_posted_and_left_to_a_person() {
    let (directory, engine, issue, review) = reviewed_once("unmarked-review", "Reviewer").await;
    let unmarked: super::RunCompletion = serde_json::from_value(serde_json::json!({
        "status": "succeeded",
        "body": "## Blocking Issues\n\nThe date field still accepts the 31st of February.",
    }))
    .unwrap();

    let run = engine.complete_run(review, unmarked).await.unwrap();

    assert_eq!(run.status, "succeeded", "error: {:?}", run.error);
    assert_eq!(run.error, None);
    let task = IssueService::new(&engine.db).get(issue).await.unwrap();
    assert_eq!(task.status, "blocked");
    assert!(task.pinned_comment_id.is_some());
    let said = comments(&engine, issue).await;
    let (author, body, pinned) = &said[said.len() - 2];
    assert_eq!(author, "agent");
    assert!(
        body.contains("31st of February"),
        "the review is posted: {body}"
    );
    assert!(!pinned);
    let (author, note, pinned) = &said[said.len() - 1];
    assert_eq!(author, "server");
    assert!(pinned, "the note is what the blocked task shows");
    assert_eq!(
            note,
            "Reviewer ended its turn without recording a verdict or a question. Its closing message is Reviewer's last message. Answer here to give it another turn with your answer, or move the task yourself."
        );
    assert!(!note.contains("said nothing"));
    assert!(!note.contains("above"), "{note}");
    assert_eq!(waiting(&engine, issue).await, 0, "nothing else was started");

    let _ = fs::remove_dir_all(directory);
}

/// An agent that has never judged work waits the same way.
#[tokio::test]
async fn work_that_ends_without_a_verdict_is_posted_and_left_to_a_person() {
    let (directory, engine, issue, turn) = reviewed_once("unmarked-work", "Developer").await;
    let unmarked: super::RunCompletion = serde_json::from_value(serde_json::json!({
        "status": "succeeded",
        "body": "I looked into the date field and I think the fix belongs in the parser.",
    }))
    .unwrap();

    let run = engine.complete_run(turn, unmarked).await.unwrap();

    assert_eq!(run.status, "succeeded", "error: {:?}", run.error);
    assert_eq!(
        IssueService::new(&engine.db)
            .get(issue)
            .await
            .unwrap()
            .status,
        "blocked"
    );
    let said = comments(&engine, issue).await;
    let (_, note, pinned) = &said[said.len() - 1];
    assert!(pinned);
    assert!(
        note.starts_with("Developer ended its turn without recording a verdict or a question."),
        "got {note}"
    );
    assert_eq!(waiting(&engine, issue).await, 0);

    let _ = fs::remove_dir_all(directory);
}

/// A turn with no closing message at all still said nothing, and failed.
#[tokio::test]
async fn a_turn_with_no_closing_message_still_fails() {
    let (directory, engine, issue, turn) = reviewed_once("silent", "Reviewer").await;
    let silent: super::RunCompletion =
        serde_json::from_value(serde_json::json!({ "status": "succeeded", "body": "  " })).unwrap();

    let run = engine.complete_run(turn, silent).await.unwrap();

    assert_eq!(run.status, "failed");
    assert!(run.error.unwrap().contains("said nothing"));
    // It goes to a person as a failure, not as a turn waiting for a verdict.
    let note = pinned_note(&engine, issue).await;
    assert!(note.starts_with("Reviewer's run failed"), "got {note}");

    // No preflight is seeded, so the turn the resume starts is refused: the
    // task stays blocked with its reason, and the refusal names the reviewer,
    // not the status's first agent.
    let refused = engine
        .resume_issue(issue, "")
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("has not passed preflight"), "{refused}");
    let reviewer: Uuid = sqlx::query_scalar("select agent_id from runs where id = ?")
        .bind(turn)
        .fetch_one(&engine.db.pool)
        .await
        .unwrap();
    assert!(refused.contains(&reviewer.to_string()), "{refused}");
    let note = pinned_note(&engine, issue).await;
    assert!(note.starts_with("Reviewer's run failed"), "got {note}");

    let _ = fs::remove_dir_all(directory);
}

/// A harness that never reached its model wrote something too, but it is a
/// failure with a reason, not a turn waiting for a verdict.
#[tokio::test]
async fn a_harness_failure_is_not_mistaken_for_a_missing_verdict() {
    let (directory, engine, issue, turn) = reviewed_once("provider", "Developer").await;
    let refused: super::RunCompletion = serde_json::from_value(serde_json::json!({
        "status": "succeeded",
        "body": "Error: model not found",
        "transcript": "{\"type\":\"agent_end\",\"finalError\":\"404 model not found\"}",
    }))
    .unwrap();

    let run = engine.complete_run(turn, refused).await.unwrap();

    assert_eq!(run.status, "failed");
    assert!(run.error.unwrap().contains("404 model not found"));
    let note = pinned_note(&engine, issue).await;
    assert!(note.starts_with("Developer's run failed"), "got {note}");

    let _ = fs::remove_dir_all(directory);
}

/// A person asking for changes after the reviewer approved sends the task
/// back to the developer, even though the head already carries a verdict:
/// only the reviewer who gave it is held back.
#[tokio::test]
async fn requesting_changes_after_an_approval_starts_the_developer() {
    let directory = env::temp_dir().join(format!("hulahoop-human-rework-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (developer, reviewer, issue, head, review_run) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    let now = Utc::now() - Duration::seconds(3);
    for (id, name) in [(developer, "Developer"), (reviewer, "Reviewer")] {
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','model-x',?,?)")
                .bind(id).bind(workspace).bind(name).bind(now).bind(now).execute(&db.pool).await.unwrap();
    }
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,null,null,'RWK-2',2,'Task','in_review',?,?)")
            .bind(issue).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    for (id, agent) in [(head, developer), (review_run, reviewer)] {
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,null,?,1,'main','prompt','/tmp','succeeded','model-x',?)")
                .bind(id).bind(issue).bind(agent).bind(now).execute(&db.pool).await.unwrap();
    }
    sqlx::query("insert into reviews (id, issue_id, reviewed_run_id, reviewer_run_id, verdict, body, created_at) values (?,?,?,?,'approved','Looks good.',?)")
            .bind(Uuid::now_v7()).bind(issue).bind(head).bind(review_run).bind(now)
            .execute(&db.pool).await.unwrap();
    sqlx::query("update issues set current_run_id = ? where id = ?")
        .bind(head)
        .bind(issue)
        .execute(&db.pool)
        .await
        .unwrap();

    let engine = Engine::new(db);
    engine.set_workflow(workspace, DOC).await.unwrap();
    engine
        .transition(issue, hulahoop_core::IssueEvent::RequestChanges)
        .await
        .unwrap();

    let agent: Uuid =
        sqlx::query_scalar("select agent_id from runs where issue_id = ? and status = 'queued'")
            .bind(issue)
            .fetch_one(&engine.db.pool)
            .await
            .unwrap();
    assert_eq!(agent, developer);

    // The rework finishes: the reviewer judges it, the newest work, and is
    // not held back by the verdict it gave the old head.
    let rework: Uuid =
        sqlx::query_scalar("select id from runs where issue_id = ? and status = 'queued'")
            .bind(issue)
            .fetch_one(&engine.db.pool)
            .await
            .unwrap();
    let completion: super::RunCompletion = serde_json::from_value(serde_json::json!({
        "status": "succeeded",
        "body": "Rebased on main.",
    }))
    .unwrap();
    super::record_turn_result(&engine, rework, Some("done"), None).await;
    engine.complete_run(rework, completion).await.unwrap();
    let task = IssueService::new(&engine.db).get(issue).await.unwrap();
    assert_eq!(task.current_run_id, Some(rework));
    let agent: Uuid =
        sqlx::query_scalar("select agent_id from runs where issue_id = ? and status = 'queued'")
            .bind(issue)
            .fetch_one(&engine.db.pool)
            .await
            .unwrap();
    assert_eq!(agent, reviewer);

    // The reviewer asks for changes: the developer's next turn names the
    // review as its parent, so the findings reach the run that fixes them.
    let review: Uuid =
        sqlx::query_scalar("select id from runs where issue_id = ? and status = 'queued'")
            .bind(issue)
            .fetch_one(&engine.db.pool)
            .await
            .unwrap();
    let verdict: super::RunCompletion = serde_json::from_value(serde_json::json!({
        "status": "succeeded",
        "body": "Fix the target date field.",
    }))
    .unwrap();
    super::record_turn_result(&engine, review, Some("changes_requested"), None).await;
    engine.complete_run(review, verdict).await.unwrap();
    let (agent, parent): (Uuid, Option<Uuid>) = sqlx::query_as(
        "select agent_id, parent_run_id from runs where issue_id = ? and status = 'queued'",
    )
    .bind(issue)
    .fetch_one(&engine.db.pool)
    .await
    .unwrap();
    assert_eq!(agent, developer);
    assert_eq!(parent, Some(review));

    let _ = fs::remove_dir_all(directory);
}

//! A run a person's comment started is handed that comment: in its prompt
//! with the rule to open with a reply, in `input.json` as `started_by`, and
//! in the envelope as `first_words`, which tells the runner to send the
//! agent's first text. A run with no stamp is handed none of it.

use super::build_run_spec;
use crate::db::Db;
use crate::engine::Engine;
use crate::model::Run;
use chrono::{Duration, Utc};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::{env, fs};
use uuid::Uuid;

const COMMENT: &str = "Use ISO dates in the export.\nThe old format confuses the bank.";
const SECTION: &str = "# This turn was started by a comment";
const RULE: &str = "Open your turn with one or two sentences, before any tool call: what you took from this comment and what you will do first. They are shown on the task as your reply.";

struct Fixture {
    directory: PathBuf,
    engine: Engine,
    workspace: Uuid,
    agent: Uuid,
}

async fn fixture() -> Fixture {
    let directory = env::temp_dir().join(format!("hulahoop-started-by-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let agent = Uuid::now_v7();
    let now = Utc::now() - Duration::seconds(30);
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?, 'Developer','fake','fake',?,?)")
        .bind(agent).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    Fixture {
        directory,
        engine: Engine::new(db),
        workspace,
        agent,
    }
}

/// What a claim of one run handed over.
struct Handed {
    envelope: Value,
    input: Value,
    prompt: String,
}

impl Fixture {
    /// A task with no repository, in progress.
    async fn task(&self, number: i64) -> Uuid {
        let issue = Uuid::now_v7();
        let now = Utc::now() - Duration::seconds(20);
        sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,null,null,?,?,'Task','in_progress',?,?)")
            .bind(issue).bind(self.workspace).bind(format!("SB-{number}")).bind(number)
            .bind(now).bind(now).execute(&self.engine.db.pool).await.unwrap();
        issue
    }

    /// A running run of the Developer on `issue`, created now.
    async fn run(&self, issue: Uuid) -> Uuid {
        let run = Uuid::now_v7();
        let artifacts = self.directory.join(run.to_string());
        fs::create_dir_all(&artifacts).unwrap();
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,null,?,1,'','prompt',?,'running','fake',?)")
            .bind(run).bind(issue).bind(self.agent)
            .bind(artifacts.to_string_lossy().to_string()).bind(Utc::now())
            .execute(&self.engine.db.pool).await.unwrap();
        run
    }

    async fn claim(&self, run: Uuid) -> Handed {
        let run: Run = sqlx::query_as("select * from runs where id = ?")
            .bind(run)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap();
        let envelope = build_run_spec(&self.engine, &run).await.unwrap();
        let directory = Path::new(&run.artifact_dir);
        Handed {
            envelope,
            input: serde_json::from_str(&fs::read_to_string(directory.join("input.json")).unwrap())
                .unwrap(),
            prompt: fs::read_to_string(directory.join("prompt.md")).unwrap(),
        }
    }

    fn clean_up(self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

/// Done when 5: the stamped run's prompt carries the comment's text and the
/// opening rule; its input has `started_by`; its envelope `first_words`.
#[tokio::test]
async fn a_stamped_run_is_handed_the_comment_that_started_it() {
    let fixture = fixture().await;
    let issue = fixture.task(1).await;
    let comment = fixture
        .engine
        .human_comment(issue, None, COMMENT)
        .await
        .unwrap();
    let run = fixture.run(issue).await;
    fixture.engine.started_by(issue, comment).await;

    let handed = fixture.claim(run).await;

    assert_eq!(handed.envelope["first_words"], Value::Bool(true));
    let started_by = &handed.input["started_by"];
    assert_eq!(started_by["body"], COMMENT, "{started_by}");
    assert!(started_by["author"].is_string(), "{started_by}");
    assert!(started_by["created_at"].is_string(), "{started_by}");
    let at = handed.prompt.find(SECTION).expect("the section");
    let section = &handed.prompt[at..];
    assert!(section.contains(" wrote:"), "{section}");
    assert!(
        section.contains("> Use ISO dates in the export.\n> The old format confuses the bank."),
        "{section}"
    );
    assert!(section.contains(RULE), "{section}");
    fixture.clean_up();
}

/// Done when 3: a run with no stamp gets no section, no `started_by` and no
/// `first_words`, even on a task a person has commented on.
#[tokio::test]
async fn a_run_with_no_stamp_is_handed_none_of_it() {
    let fixture = fixture().await;
    let issue = fixture.task(2).await;
    fixture
        .engine
        .human_comment(issue, None, COMMENT)
        .await
        .unwrap();
    let run = fixture.run(issue).await;

    let handed = fixture.claim(run).await;

    assert_ne!(handed.envelope["first_words"], Value::Bool(true));
    assert!(
        handed.input.get("started_by").is_none_or(Value::is_null),
        "{}",
        handed.input
    );
    assert!(!handed.prompt.contains(SECTION), "{}", handed.prompt);
    assert!(!handed.prompt.contains(RULE));
    fixture.clean_up();
}

/// The stamp rule: a run that was live before the comment is left alone.
#[tokio::test]
async fn a_run_older_than_the_comment_is_not_stamped() {
    let fixture = fixture().await;
    let issue = fixture.task(3).await;
    let run = fixture.run(issue).await;
    let comment = fixture
        .engine
        .human_comment(issue, None, COMMENT)
        .await
        .unwrap();

    fixture.engine.started_by(issue, comment).await;

    let handed = fixture.claim(run).await;
    assert_ne!(handed.envelope["first_words"], Value::Bool(true));
    assert!(!handed.prompt.contains(SECTION));
    fixture.clean_up();
}

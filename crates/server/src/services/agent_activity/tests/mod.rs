//! An agent's activity log, read from seeded rows: each kind of line, its
//! wording from the plan's table, paging and the workspace scope.

use super::*;
use crate::services::testing::TestDb;
use chrono::Duration;
use serde_json::json;

const TITLE: &str = "Set up how the website is built";
const PICKED_UP: &str = "Picked up EX-1: Set up how the website is built";

/// A minute of the day the seeded turns happen on.
fn at(minute: i64) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-12-11T10:00:00Z")
        .unwrap()
        .with_timezone(&Utc)
        + Duration::minutes(minute)
}

/// A run as the runner leaves it; the minutes are offsets from `at(0)`.
struct Turn<'a> {
    status: &'a str,
    started: Option<i64>,
    finished: Option<i64>,
    summary: Option<&'a str>,
    error: Option<&'a str>,
    category: Option<&'a str>,
    counts: (Option<i64>, Option<i64>),
}

/// A turn that started at `started` and ended at `started + 10` as `status`.
fn turn(status: &str, started: i64) -> Turn<'_> {
    Turn {
        status,
        started: Some(started),
        finished: Some(started + 10),
        summary: None,
        error: None,
        category: None,
        counts: (None, None),
    }
}

/// One workspace with the agent Builder and the task EX-1.
struct Log {
    db: TestDb,
    workspace: Uuid,
    agent: Uuid,
    task: Uuid,
}

impl Log {
    async fn new() -> Log {
        let (db, workspace) = TestDb::new("agent-activity").await;
        let task = Uuid::now_v7();
        sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, status, created_at, updated_at) values (?,?,'EX-1',1,?,'in_progress',?,?)")
            .bind(task).bind(workspace).bind(TITLE).bind(at(0).to_rfc3339()).bind(at(0).to_rfc3339())
            .execute(&db.pool).await.unwrap();
        let mut log = Log {
            db,
            workspace,
            agent: Uuid::nil(),
            task,
        };
        log.agent = log.add_agent("Builder").await;
        log
    }

    async fn add_agent(&self, name: &str) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','model-x',?,?)")
            .bind(id).bind(self.workspace).bind(name).bind(at(0).to_rfc3339()).bind(at(0).to_rfc3339())
            .execute(&self.db.pool).await.unwrap();
        id
    }

    async fn run(&self, turn: Turn<'_>) -> Uuid {
        self.run_by(self.agent, turn).await
    }

    async fn run_by(&self, agent: Uuid, turn: Turn<'_>) -> Uuid {
        let id = Uuid::now_v7();
        let time = |minute: Option<i64>| minute.map(|m| at(m).to_rfc3339());
        sqlx::query("insert into runs (id, issue_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, started_at, finished_at, summary, error, failure_category, additions, deletions, created_at) values (?,?,?,1,'main','prompt','/tmp',?,'model-x',?,?,?,?,?,?,?,?)")
            .bind(id).bind(self.task).bind(agent).bind(turn.status)
            .bind(time(turn.started)).bind(time(turn.finished))
            .bind(turn.summary).bind(turn.error).bind(turn.category)
            .bind(turn.counts.0).bind(turn.counts.1).bind(at(0).to_rfc3339())
            .execute(&self.db.pool).await.unwrap();
        id
    }

    /// A comment the agent left at the end of `run`'s turn.
    async fn comment(&self, run: Uuid, body: &str, pinned: bool, minute: i64) {
        sqlx::query("insert into comments (id, issue_id, author_type, body, pinned, created_at, run_id) values (?,?,'agent',?,?,?,?)")
            .bind(Uuid::now_v7()).bind(self.task).bind(body).bind(pinned).bind(at(minute).to_rfc3339()).bind(run)
            .execute(&self.db.pool).await.unwrap();
    }

    /// A succeeded `open_pr` job that pushed `run`'s head as pull request `number`.
    async fn pull(&self, run: Uuid, number: i64, minute: i64) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query("insert into runner_jobs (id, issue_id, kind, payload, status, result, finished_at, created_at) values (?,?,'open_pr',?,'succeeded',?,?,?)")
            .bind(id).bind(self.task)
            .bind(json!({ "run_id": run, "text": "" }).to_string())
            .bind(json!({ "pr_number": number }).to_string())
            .bind(at(minute).to_rfc3339()).bind(at(minute).to_rfc3339())
            .execute(&self.db.pool).await.unwrap();
        id
    }

    async fn page(&self) -> ActivityPage {
        self.page_of(self.agent, None, 50).await
    }

    async fn page_of(
        &self,
        agent: Uuid,
        before: Option<DateTime<Utc>>,
        limit: i64,
    ) -> ActivityPage {
        AgentActivityService::new(&self.db)
            .page(self.workspace, agent, before, limit)
            .await
            .unwrap()
    }

    async fn texts(&self) -> Vec<String> {
        self.page()
            .await
            .lines
            .into_iter()
            .map(|line| line.text)
            .collect()
    }
}

/// Done when 1: a turn that started, opened a pull request and finished
/// gives three lines with their own times, newest first.
#[tokio::test]
async fn a_turn_that_opened_a_pull_request_gives_three_lines_newest_first() {
    let log = Log::new().await;
    let run = log
        .run(Turn {
            summary: Some("Built the site with Vite\n\nAnd more."),
            ..turn("succeeded", 0)
        })
        .await;
    let job = log.pull(run, 1, 15).await;

    let page = log.page().await;

    assert!(!page.more);
    let lines: Vec<_> = page
        .lines
        .iter()
        .map(|l| {
            (
                l.id.clone(),
                l.at,
                l.kind.as_str(),
                l.text.as_str(),
                l.failed,
            )
        })
        .collect();
    assert_eq!(
        lines,
        [
            (
                format!("pull:{job}"),
                at(15),
                "pull_request",
                "Opened pull request #1",
                false
            ),
            (
                format!("{run}:end"),
                at(10),
                "finished",
                "Finished: Built the site with Vite",
                false
            ),
            (format!("{run}:start"), at(0), "picked_up", PICKED_UP, false),
        ]
    );
    for line in &page.lines {
        assert_eq!(
            (
                line.run_id,
                line.run_status.as_str(),
                line.issue_key.as_str()
            ),
            (run, "succeeded", "EX-1")
        );
    }
}

/// A later push to the same pull request says "Updated", with the pushed
/// run's line counts when both are known.
#[tokio::test]
async fn a_later_push_to_the_same_pull_request_is_an_update() {
    let log = Log::new().await;
    let first = log.run(turn("succeeded", 0)).await;
    log.pull(first, 1, 12).await;
    let counted = log
        .run(Turn {
            counts: (Some(120), Some(14)),
            ..turn("succeeded", 20)
        })
        .await;
    log.pull(counted, 1, 32).await;
    let uncounted = log
        .run(Turn {
            counts: (Some(5), None),
            ..turn("succeeded", 40)
        })
        .await;
    log.pull(uncounted, 1, 52).await;

    let pulls: Vec<String> = log
        .page()
        .await
        .lines
        .into_iter()
        .filter(|l| l.kind == "pull_request")
        .map(|l| l.text)
        .collect();

    assert_eq!(
        pulls,
        [
            "Updated pull request #1",
            "Updated pull request #1 (+120 \u{2212}14)",
            "Opened pull request #1"
        ]
    );
}

/// Done when 2: a turn that stopped to ask shows the question's first line,
/// instead of a "Finished" line.
#[tokio::test]
async fn a_turn_that_asked_shows_the_question_instead_of_finished() {
    let log = Log::new().await;
    let run = log
        .run(Turn {
            summary: Some("I looked at the build."),
            ..turn("succeeded", 0)
        })
        .await;
    log.comment(
        run,
        "Should the site be built with Vite?\n\nThe two options are…",
        true,
        10,
    )
    .await;

    let page = log.page().await;

    assert_eq!(
        log.texts().await,
        [
            "Stopped to ask: Should the site be built with Vite?",
            PICKED_UP
        ]
    );
    assert_eq!(
        (page.lines[0].kind.as_str(), page.lines[0].at),
        ("asked", at(10))
    );
}

/// Done when 3: with no summary and no note there are still "Picked up" and
/// "Finished." lines.
#[tokio::test]
async fn a_turn_with_no_summary_and_no_note_still_finishes() {
    let log = Log::new().await;
    log.run(turn("succeeded", 0)).await;

    assert_eq!(log.texts().await, ["Finished.", PICKED_UP]);
}

/// With no summary, the note the agent left is used, not the comment that
/// announced the pull request.
#[tokio::test]
async fn with_no_summary_the_agent_note_is_used() {
    let log = Log::new().await;
    let run = log.run(turn("succeeded", 0)).await;
    log.comment(
        run,
        "Opened pull request #3: https://example.com/pull/3",
        false,
        10,
    )
    .await;
    log.comment(run, "Wrote the build script\n\n- more", false, 11)
        .await;

    assert_eq!(
        log.texts().await,
        ["Finished: Wrote the build script", PICKED_UP]
    );
}

/// Done when 2: a failed turn gives its reason in plain words.
#[tokio::test]
async fn a_failed_turn_gives_its_reason_in_plain_words() {
    let log = Log::new().await;
    log.run(Turn {
        category: Some("auth"),
        error: Some("401 unauthorized"),
        ..turn("failed", 0)
    })
    .await;
    log.run(Turn {
        category: Some("other"),
        error: Some("agent exited: {\"code\":1}"),
        ..turn("failed", 20)
    })
    .await;
    log.run(turn("failed", 40)).await;

    let page = log.page().await;
    let ends: Vec<_> = page
        .lines
        .iter()
        .filter(|l| l.kind != "picked_up")
        .map(|l| (l.kind.as_str(), l.text.as_str(), l.failed))
        .collect();

    assert_eq!(
        ends,
        [
            ("failed", "Failed.", true),
            ("failed", "Failed: agent exited", true),
            (
                "failed",
                "Failed: the sign-in was missing, expired or refused",
                true
            ),
        ]
    );
}

/// Done when 2: a timed-out turn ran out of time, and a stopped one says so.
#[tokio::test]
async fn timed_out_and_stopped_turns_say_so() {
    let log = Log::new().await;
    log.run(turn("timed_out", 0)).await;
    log.run(Turn {
        error: Some("cancelled by a human"),
        ..turn("cancelled", 20)
    })
    .await;
    log.run(Turn {
        error: Some("superseded"),
        ..turn("cancelled", 40)
    })
    .await;

    let page = log.page().await;
    let ends: Vec<_> = page
        .lines
        .iter()
        .filter(|l| l.kind != "picked_up")
        .map(|l| (l.kind.as_str(), l.text.as_str(), l.failed))
        .collect();

    assert_eq!(
        ends,
        [
            ("stopped", "Stopped.", false),
            ("stopped", "Stopped by a person", false),
            ("timed_out", "Ran out of time", true),
        ]
    );
}

/// A run that never started gives no line; a running one only its start.
#[tokio::test]
async fn a_run_that_never_started_gives_no_line() {
    let log = Log::new().await;
    let queued = log
        .run(Turn {
            started: None,
            finished: None,
            ..turn("queued", 0)
        })
        .await;
    assert!(log.texts().await.is_empty());
    // Only one live run per task, so the queued one is the one cancelled.
    sqlx::query("update runs set status = 'cancelled', error = 'cancelled by a human', finished_at = ? where id = ?")
        .bind(at(10).to_rfc3339())
        .bind(queued)
        .execute(&log.db.pool)
        .await
        .unwrap();
    log.run(Turn {
        finished: None,
        ..turn("running", 20)
    })
    .await;

    assert_eq!(log.texts().await, [PICKED_UP]);
}

/// Long and Markdown texts give their first line, without heading marks,
/// cut to 140 characters.
#[tokio::test]
async fn a_long_text_gives_its_first_line_cut() {
    let log = Log::new().await;
    log.run(Turn {
        summary: Some("\n## Done\n\nThe site builds."),
        ..turn("succeeded", 0)
    })
    .await;
    let long = "é".repeat(300);
    log.run(Turn {
        summary: Some(&long),
        ..turn("succeeded", 20)
    })
    .await;

    let texts = log.texts().await;

    assert_eq!(texts[0], format!("Finished: {}…", "é".repeat(140)));
    assert_eq!(texts[2], "Finished: Done");
}

/// Done when 4: no line shows a status code or raw JSON.
#[tokio::test]
async fn no_line_shows_a_status_code_or_json() {
    let log = Log::new().await;
    let run = log
        .run(Turn {
            summary: Some("Done"),
            ..turn("succeeded", 0)
        })
        .await;
    log.pull(run, 7, 12).await;
    log.run(turn("timed_out", 20)).await;
    log.run(Turn {
        category: Some("rate_limit"),
        error: Some("{\"error\":\"rate_limit\"}"),
        ..turn("failed", 40)
    })
    .await;
    log.run(Turn {
        category: Some("provider"),
        error: Some("{\"error\":\"overloaded\"}"),
        ..turn("failed", 60)
    })
    .await;
    log.run(Turn {
        error: Some("cancelled by a human"),
        ..turn("cancelled", 80)
    })
    .await;
    log.run(Turn {
        finished: None,
        ..turn("running", 100)
    })
    .await;

    let texts = log.texts().await;

    assert_eq!(texts.len(), 12, "{texts:?}");
    for text in &texts {
        for code in [
            "succeeded",
            "timed_out",
            "cancelled",
            "running",
            "rate_limit",
            "_",
            "{",
            "}",
        ] {
            assert!(!text.contains(code), "{text:?} shows {code:?}");
        }
    }
}

/// An agent asked for under another workspace gives nothing, and another
/// agent's turns are not in this agent's log.
#[tokio::test]
async fn the_log_is_the_agent_s_own_and_in_its_workspace() {
    let log = Log::new().await;
    let other = log.add_agent("Reviewer").await;
    log.run(turn("succeeded", 0)).await;
    log.run_by(other, turn("failed", 20)).await;

    let elsewhere = AgentActivityService::new(&log.db)
        .page(Uuid::now_v7(), log.agent, None, 50)
        .await
        .unwrap();

    assert_eq!(
        elsewhere,
        ActivityPage {
            lines: vec![],
            more: false
        }
    );
    assert_eq!(log.texts().await, ["Finished.", PICKED_UP]);
    assert_eq!(log.page_of(Uuid::now_v7(), None, 50).await.lines, vec![]);
}

/// Pages go back by time: `limit` lines and `more`, then the rest before the
/// last line's time. The limit is clamped to at least one line.
#[tokio::test]
async fn pages_go_back_by_time() {
    let log = Log::new().await;
    let run = log
        .run(Turn {
            summary: Some("Done"),
            ..turn("succeeded", 0)
        })
        .await;
    log.pull(run, 1, 15).await;

    let first = log.page_of(log.agent, None, 2).await;
    let rest = log.page_of(log.agent, Some(first.lines[1].at), 2).await;
    let one = log.page_of(log.agent, None, 0).await;

    assert_eq!((first.lines.len(), first.more), (2, true));
    assert_eq!(
        rest.lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>(),
        [PICKED_UP]
    );
    assert!(!rest.more);
    assert_eq!((one.lines.len(), one.more), (1, true));
}

/// A pull request pushed from another agent's run on the same task belongs
/// to that agent's log, not this one's.
#[tokio::test]
async fn a_pull_request_belongs_to_the_agent_whose_run_was_pushed() {
    let log = Log::new().await;
    let other = log.add_agent("Reviewer").await;
    log.run(turn("succeeded", 0)).await;
    let theirs = log.run_by(other, turn("succeeded", 20)).await;
    log.pull(theirs, 4, 35).await;

    assert_eq!(log.texts().await, ["Finished.", PICKED_UP]);
    let other_texts: Vec<String> = log
        .page_of(other, None, 50)
        .await
        .lines
        .into_iter()
        .map(|l| l.text)
        .collect();
    assert_eq!(other_texts[0], "Opened pull request #4");
}

/// The agent's first words of a turn, a reply to the comment that started
/// it, are not its handover: a turn with no summary still finishes plainly.
#[tokio::test]
async fn a_reply_is_not_read_as_the_turn_s_note() {
    let log = Log::new().await;
    let asked = Uuid::now_v7();
    sqlx::query("insert into comments (id, issue_id, author_type, body, pinned, created_at) values (?,?,'human','Use ISO dates.',0,?)")
        .bind(asked).bind(log.task).bind(at(0).to_rfc3339())
        .execute(&log.db.pool).await.unwrap();
    let run = log.run(turn("succeeded", 0)).await;
    sqlx::query("insert into comments (id, issue_id, author_type, body, pinned, created_at, run_id, replies_to_comment_id) values (?,?,'agent','ISO dates it is; the export first.',0,?,?,?)")
        .bind(Uuid::now_v7()).bind(log.task).bind(at(1).to_rfc3339()).bind(run).bind(asked)
        .execute(&log.db.pool).await.unwrap();

    assert_eq!(log.texts().await, ["Finished.", PICKED_UP]);
}

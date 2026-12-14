//! Turns a task is owed but never got.
//!
//! A turn starts when something happens to its task: a run finishing, a move,
//! a mention. A dispatch that was refused or lost, or a server that went down
//! between a run ending and the next one starting, leaves the task idle in a
//! status agents own with nothing left to wake it. The sweep here looks for
//! those tasks once at startup and then every minute, and starts the turn the
//! workflow still owes, exactly as a finished turn would have.

use anyhow::Result;
use chrono::{Duration, Utc};
use hulahoop_core::StopKind;
use std::time::Duration as StdDuration;
use uuid::Uuid;

use crate::engine::{Ended, Engine};
use crate::failures::kind::HOST_LOST;
use crate::services::{IssueService, RunService};
use std::sync::Arc;
use tokio::time;

/// How often the sweep looks again.
pub const RESUME_EVERY: StdDuration = StdDuration::from_secs(60);

/// A task touched more recently than this is left to the path that touched it:
/// a run that just finished is still being handed over, and a sweep that got
/// there first would start the agent that has just been served a second time.
const SETTLE_SECS: i64 = 60;

impl Engine {
    /// Start every turn the workflows owe and nothing is serving. Returns the
    /// tasks it started a turn for.
    ///
    /// A task whose newest run failed, timed out or was cancelled waits for a
    /// person, as it does everywhere else: starting another attempt by itself
    /// is how a broken task burns its turns. The one exception is a run the
    /// host lost: one whose stop kind is in [`HOST_LOST`] (the runner stopped
    /// heartbeating, which is what a restart looks like, the runner stopped
    /// it among others because the host was nearly out of memory, or the run
    /// could not reach Hulahoop's tools). That run is tried once more, with
    /// its turn given back; a second loss in a row goes to a person like any
    /// other failure. A lone run stopped for memory is not among them:
    /// restarting it would meet the same wall.
    pub async fn resume_owed_turns(&self) -> Result<Vec<Uuid>> {
        let settled = (Utc::now() - Duration::seconds(SETTLE_SECS)).to_rfc3339();
        // Statuses a person owns are filtered by `dispatch_if_agent_owns`; the
        // ones that can never take a turn are left out here.
        let candidates = IssueService::new(&self.db).idle_since(&settled).await?;

        let mut started = Vec::new();
        for issue_id in candidates {
            match self.resume_one(issue_id).await {
                Ok(true) => started.push(issue_id),
                Ok(false) => {}
                Err(error) => {
                    tracing::warn!(%issue_id, %error, "could not start a turn the task is owed");
                }
            }
        }
        Ok(started)
    }

    async fn resume_one(&self, issue_id: Uuid) -> Result<bool> {
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        // Only a turn the workflow names: with nobody named, a dispatch falls
        // back to the project's binding, which is a guess the sweep must not make.
        if self.next_turn_agent(&issue).await?.is_none() {
            return Ok(false);
        }
        if self.runs_since_cap(&issue).await? >= hulahoop_core::RUNS_PER_ISSUE {
            return Ok(false);
        }

        let newest = RunService::new(&self.db)
            .newest_two_with_loss(issue_id, HOST_LOST.map(StopKind::as_str))
            .await?;
        let lost = match newest.first() {
            None => false,
            Some((_, status, _)) if status == "succeeded" => false,
            Some((_, status, lost)) if status == "failed" && *lost => {
                let lost_twice = newest
                    .get(1)
                    .is_some_and(|(_, status, lost)| status == "failed" && *lost);
                if lost_twice {
                    // Two in a row is not a passing fault of the host: a
                    // person hears of it.
                    if let Some(run) = RunService::new(&self.db).newest_of_issue(issue_id).await? {
                        self.hand_failure_to_person(run.id, Ended::default())
                            .await?;
                    }
                    return Ok(false);
                }
                true
            }
            Some(_) => return Ok(false),
        };

        if lost {
            // The lost run spent a turn its agent never got to finish.
            let (agent_id, _, _) = newest[0];
            self.refund_turn(issue_id, agent_id).await;
        }
        let before = self.live_run_id(issue_id).await?;
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        Box::pin(self.dispatch_if_agent_owns(&issue)).await?;
        let after = self.live_run_id(issue_id).await?;
        let resumed = after.is_some() && after != before;
        if resumed {
            tracing::info!(issue = %issue.issue_key, lost, "started a turn the task was owed");
        }
        Ok(resumed)
    }

    async fn live_run_id(&self, issue_id: Uuid) -> Result<Option<Uuid>> {
        Ok(RunService::new(&self.db)
            .live_on(issue_id)
            .await?
            .map(|run| run.id))
    }

    /// The sweep's loop: once right away, so a restart picks up where the last
    /// process left off, then every [`RESUME_EVERY`].
    pub async fn resume_loop(self: Arc<Self>) {
        let mut ticker = time::interval(RESUME_EVERY);
        loop {
            ticker.tick().await;
            if let Err(error) = self.resume_owed_turns().await {
                tracing::warn!(%error, "looking for owed turns failed");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::db::Db;
    use crate::engine::Engine;
    use crate::services::IssueService;
    use chrono::{DateTime, Duration, Utc};
    use std::path::PathBuf;
    use std::{env, fs};
    use uuid::Uuid;

    const DOC: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: To do\n\n## To do\n\nUsers: human\n\nNext: In progress\n\n## In progress\n\nUsers: @Developer, @Reviewer\n\nNext: In review\n\n## Blocked\n\nUsers: human\n\nNext: In progress\n\n## In review\n\nUsers: human\n\nNext: Done\n\n## Done\n\nUsers: human\n\nNext: none\n";

    struct Fixture {
        engine: Engine,
        directory: PathBuf,
        repo: Uuid,
        developer: Uuid,
        reviewer: Uuid,
        issue: Uuid,
    }

    /// A task in progress, owed the Developer's turn, last touched `idle` ago.
    async fn fixture(idle: Duration) -> Fixture {
        let directory = env::temp_dir().join(format!("hulahoop-resume-{}", Uuid::now_v7()));
        let db = Db::open(&directory).await.unwrap();
        let workspace = db.seed_local().await.unwrap();
        let (project, repo, developer, reviewer, issue) = (
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
        );
        let then = Utc::now() - idle;
        sqlx::query(
            "insert into projects (id, workspace_id, name, created_at) values (?,?, 'Resume',?)",
        )
        .bind(project)
        .bind(workspace)
        .bind(then)
        .execute(&db.pool)
        .await
        .unwrap();
        sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at, onboarded_at) values (?,?, 'repo','/tmp/repo','1',?, '2026-01-01T00:00:00Z')")
            .bind(repo).bind(project).bind(then).execute(&db.pool).await.unwrap();
        for (id, name) in [(developer, "Developer"), (reviewer, "Reviewer")] {
            sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','model-x',?,?)")
                .bind(id).bind(workspace).bind(name).bind(then).bind(then).execute(&db.pool).await.unwrap();
            sqlx::query("insert into agent_preflight (agent_id, repo_id, ok, detail, checked_at) values (?,?,1,'ok',?)")
                .bind(id).bind(repo).bind(then).execute(&db.pool).await.unwrap();
        }
        sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, turn_queue, turn_served, turns_used, created_at, updated_at) values (?,?,?,?, 'RES-1',1,'Task','in_progress','[\"Developer\",\"Reviewer\"]','[]',1,?,?)")
            .bind(issue).bind(workspace).bind(project).bind(repo).bind(then).bind(then)
            .execute(&db.pool).await.unwrap();
        let engine = Engine::new(db);
        engine.set_workflow(workspace, DOC).await.unwrap();
        // Setting the workflow is not a touch of the task.
        sqlx::query("update issues set updated_at = ? where id = ?")
            .bind(then)
            .bind(issue)
            .execute(&engine.db.pool)
            .await
            .unwrap();
        Fixture {
            engine,
            directory,
            repo,
            developer,
            reviewer,
            issue,
        }
    }

    impl Fixture {
        async fn finished_run(&self, at: DateTime<Utc>, status: &str, error: Option<&str>) {
            sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, error, model, created_at, finished_at) values (?,?,?,?,1,'main','prompt','/tmp',?,?,'model-x',?,?)")
                .bind(Uuid::now_v7()).bind(self.issue).bind(self.repo).bind(self.developer)
                .bind(status).bind(error).bind(at).bind(at)
                .execute(&self.engine.db.pool).await.unwrap();
        }

        /// A failed run the runner or the server ended with `kind`.
        async fn stopped_run(&self, at: DateTime<Utc>, kind: &str, error: &str) {
            sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, error, stop_kind, model, created_at, finished_at) values (?,?,?,?,1,'main','prompt','/tmp','failed',?,?,'model-x',?,?)")
                .bind(Uuid::now_v7()).bind(self.issue).bind(self.repo).bind(self.developer)
                .bind(error).bind(kind).bind(at).bind(at)
                .execute(&self.engine.db.pool).await.unwrap();
        }

        /// A turn the Developer finished, with the head it published if any.
        async fn worked(&self, at: DateTime<Utc>, head: Option<&str>) -> Uuid {
            let id = Uuid::now_v7();
            sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, head_bookmark, created_at, finished_at) values (?,?,?,?,1,'main','prompt','/tmp','succeeded','model-x',?,?,?)")
                .bind(id).bind(self.issue).bind(self.repo).bind(self.developer)
                .bind(head).bind(at).bind(at)
                .execute(&self.engine.db.pool).await.unwrap();
            id
        }

        /// A turn the Reviewer finished, and its id.
        async fn reviewed(&self, at: DateTime<Utc>) -> Uuid {
            let id = Uuid::now_v7();
            sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at, finished_at) values (?,?,?,?,1,'main','prompt','/tmp','succeeded','model-x',?,?)")
                .bind(id).bind(self.issue).bind(self.repo).bind(self.reviewer)
                .bind(at).bind(at)
                .execute(&self.engine.db.pool).await.unwrap();
            id
        }

        async fn live_parent(&self) -> Option<Uuid> {
            let (parent,): (Option<Uuid>,) = sqlx::query_as(
                "select parent_run_id from runs where issue_id = ? and status in ('queued', 'running')",
            )
            .bind(self.issue)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap();
            parent
        }

        async fn live_runs(&self) -> i64 {
            let (count,): (i64,) = sqlx::query_as(
                "select count(*) from runs where issue_id = ? and status in ('queued', 'running')",
            )
            .bind(self.issue)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap();
            count
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.directory);
        }
    }

    /// Wording no matcher knows: the kind alone has to decide.
    const LOST: &str = "Reworded: the runner went quiet.";
    const SHORT: &str = "Reworded: the runner made room on the host by stopping this run.";

    /// The HUL-5 case: a task owed a turn that nothing started.
    #[tokio::test]
    async fn an_owed_turn_nobody_started_starts() {
        let task = fixture(Duration::minutes(10)).await;
        assert_eq!(
            task.engine.resume_owed_turns().await.unwrap(),
            vec![task.issue]
        );
        assert_eq!(task.live_runs().await, 1);
        // Once started, the next sweep leaves it alone.
        assert!(task.engine.resume_owed_turns().await.unwrap().is_empty());
        assert_eq!(task.live_runs().await, 1);
    }

    /// A task touched a moment ago belongs to whatever touched it.
    #[tokio::test]
    async fn a_task_just_touched_is_left_alone() {
        let task = fixture(Duration::seconds(5)).await;
        assert!(task.engine.resume_owed_turns().await.unwrap().is_empty());
        assert_eq!(task.live_runs().await, 0);
    }

    /// A failure is for a person to look at; starting again by itself is how a
    /// broken task burns its turns.
    #[tokio::test]
    async fn a_failed_run_waits_for_a_person() {
        let task = fixture(Duration::minutes(10)).await;
        task.finished_run(
            Utc::now() - Duration::minutes(5),
            "failed",
            Some("the agent exited with 1"),
        )
        .await;
        assert!(task.engine.resume_owed_turns().await.unwrap().is_empty());
        assert_eq!(task.live_runs().await, 0);
    }

    /// No sentence fallback: the old openings, on a run that carries no
    /// kind (an older runner), are ordinary failures for a person.
    #[tokio::test]
    async fn the_old_openings_without_a_kind_wait_for_a_person() {
        for error in [
            "the runner stopped heartbeating, so the run was declared dead",
            "the host ran out of memory, so this run was stopped: it was the newest one running.",
            "the run could not reach Hulahoop's tools: the endpoint answered 503.",
        ] {
            let task = fixture(Duration::minutes(10)).await;
            task.finished_run(Utc::now() - Duration::minutes(5), "failed", Some(error))
                .await;
            assert!(
                task.engine.resume_owed_turns().await.unwrap().is_empty(),
                "{error}"
            );
            assert_eq!(task.live_runs().await, 0, "{error}");
        }
    }

    /// A lone memory stop, a refused report and a server error are not the
    /// host's passing loss: the sweep leaves them to a person.
    #[tokio::test]
    async fn only_the_host_lost_kinds_are_tried_once_more() {
        for kind in [
            "memory_lone",
            "report_refused",
            "server_error",
            "setup",
            "signal",
        ] {
            let task = fixture(Duration::minutes(10)).await;
            task.stopped_run(Utc::now() - Duration::minutes(5), kind, SHORT)
                .await;
            assert!(
                task.engine.resume_owed_turns().await.unwrap().is_empty(),
                "{kind}"
            );
            assert_eq!(task.live_runs().await, 0, "{kind}");
        }
    }

    /// A run the host lost (a restart) is tried once more with its turn given
    /// back; a second loss in a row waits for a person.
    #[tokio::test]
    async fn a_run_lost_to_a_restart_is_tried_once_more() {
        let task = fixture(Duration::minutes(10)).await;
        task.stopped_run(Utc::now() - Duration::minutes(5), "host_lost", LOST)
            .await;
        assert_eq!(
            task.engine.resume_owed_turns().await.unwrap(),
            vec![task.issue]
        );
        assert_eq!(task.live_runs().await, 1);
        // The lost turn came back before the new one was spent.
        assert_eq!(
            IssueService::new(&task.engine.db)
                .get(task.issue)
                .await
                .unwrap()
                .turns_used,
            1
        );

        let again = fixture(Duration::minutes(10)).await;
        again
            .stopped_run(Utc::now() - Duration::minutes(6), "host_lost", LOST)
            .await;
        again
            .stopped_run(Utc::now() - Duration::minutes(5), "host_lost", LOST)
            .await;
        assert!(again.engine.resume_owed_turns().await.unwrap().is_empty());
        assert_eq!(again.live_runs().await, 0);
    }

    /// A run the runner stopped because the host was nearly out of memory
    /// was cut short by the host too: it starts again with its turn back.
    #[tokio::test]
    async fn a_run_stopped_for_memory_is_queued_again() {
        let task = fixture(Duration::minutes(10)).await;
        task.stopped_run(Utc::now() - Duration::minutes(5), "memory_queued", SHORT)
            .await;
        assert_eq!(
            task.engine.resume_owed_turns().await.unwrap(),
            vec![task.issue]
        );
        assert_eq!(task.live_runs().await, 1);
        assert_eq!(
            IssueService::new(&task.engine.db)
                .get(task.issue)
                .await
                .unwrap()
                .turns_used,
            1
        );
    }

    /// A run that could not reach Hulahoop's tools was stopped by the host,
    /// not judged by its agent: it is tried once more with its turn given
    /// back, and a second such failure in a row waits for a person.
    #[tokio::test]
    async fn a_run_that_could_not_reach_its_tools_is_retried_once() {
        const UNREACHABLE: &str = "Reworded: the tools endpoint answered 503.";
        let task = fixture(Duration::minutes(10)).await;
        task.stopped_run(
            Utc::now() - Duration::minutes(5),
            "tools_unreachable",
            UNREACHABLE,
        )
        .await;
        assert_eq!(
            task.engine.resume_owed_turns().await.unwrap(),
            vec![task.issue]
        );
        assert_eq!(task.live_runs().await, 1);
        assert_eq!(
            IssueService::new(&task.engine.db)
                .get(task.issue)
                .await
                .unwrap()
                .turns_used,
            1
        );

        let again = fixture(Duration::minutes(10)).await;
        for minutes in [6, 5] {
            again
                .stopped_run(
                    Utc::now() - Duration::minutes(minutes),
                    "tools_unreachable",
                    UNREACHABLE,
                )
                .await;
        }
        assert!(again.engine.resume_owed_turns().await.unwrap().is_empty());
        assert_eq!(again.live_runs().await, 0);
    }

    /// HUL-55 and HUL-56: the Developer's rework was stopped for memory, and
    /// the run that replaced it was handed the stopped run instead of the
    /// review. With nothing to answer it changed nothing, and the task blocked.
    #[tokio::test]
    async fn a_run_that_replaces_a_lost_one_answers_the_same_turn() {
        let task = fixture(Duration::minutes(10)).await;
        let review = task.reviewed(Utc::now() - Duration::minutes(8)).await;
        task.stopped_run(Utc::now() - Duration::minutes(5), "memory_queued", SHORT)
            .await;
        assert_eq!(
            task.engine.resume_owed_turns().await.unwrap(),
            vec![task.issue]
        );
        assert_eq!(task.live_parent().await, Some(review));
    }

    /// A change request stays the turn to answer until the work changes: a
    /// Developer turn that finished without touching it did not answer it.
    #[tokio::test]
    async fn an_open_change_request_is_handed_over_until_the_work_changes() {
        let task = fixture(Duration::minutes(10)).await;
        let pool = &task.engine.db.pool;
        let head = task
            .worked(Utc::now() - Duration::minutes(9), Some("issue/x/head/1"))
            .await;
        let review = task.reviewed(Utc::now() - Duration::minutes(8)).await;
        sqlx::query("insert into reviews (id, issue_id, reviewed_run_id, reviewer_run_id, verdict, body, created_at) values (?,?,?,?,'changes_requested','Fix the date field.',?)")
            .bind(Uuid::now_v7()).bind(task.issue).bind(head).bind(review).bind(Utc::now())
            .execute(pool).await.unwrap();
        sqlx::query("update issues set current_run_id = ? where id = ?")
            .bind(head)
            .bind(task.issue)
            .execute(pool)
            .await
            .unwrap();
        // The Developer's next turn changed nothing.
        task.worked(Utc::now() - Duration::minutes(5), None).await;

        assert_eq!(
            task.engine.resume_owed_turns().await.unwrap(),
            vec![task.issue]
        );
        assert_eq!(task.live_parent().await, Some(review));
    }
}

//! What the runner reports and asks for: jobs, heartbeats, events and a run's
//! completion, and what a completed turn sets off.

use super::*;

impl Engine {
    pub async fn queue_job(
        &self,
        repo_id: Uuid,
        issue_id: Option<Uuid>,
        kind: &str,
        payload: serde_json::Value,
    ) -> Result<Uuid> {
        let id = Uuid::now_v7();
        sqlx::query(
            "insert into runner_jobs (id, repo_id, issue_id, kind, payload, status, created_at)
             values (?, ?, ?, ?, ?, 'queued', ?)",
        )
        .bind(id)
        .bind(repo_id)
        .bind(issue_id)
        .bind(kind)
        .bind(payload.to_string())
        .bind(crate::db::now_rfc3339())
        .execute(&self.db.pool)
        .await?;
        Ok(id)
    }

    /// Keeps a run alive and answers with its status, so a runner still
    /// working on a run the server has cancelled or declared dead stops it. A
    /// pid or pgid of zero says the agent has exited: a cancel must not
    /// signal a group whose number the system may since have handed out
    /// again.
    pub async fn heartbeat(
        &self,
        run_id: Uuid,
        pid: Option<i64>,
        pgid: Option<i64>,
    ) -> Result<Option<String>> {
        sqlx::query(
            "update runs set last_heartbeat_at = ?,
                pid = case when ? = 0 then null else coalesce(?, pid) end,
                pgid = case when ? = 0 then null else coalesce(?, pgid) end
              where id = ?",
        )
        .bind(crate::db::now_rfc3339())
        .bind(pid)
        .bind(pid)
        .bind(pgid)
        .bind(pgid)
        .bind(run_id)
        .execute(&self.db.pool)
        .await?;
        let status: Option<(String,)> = sqlx::query_as("select status from runs where id = ?")
            .bind(run_id)
            .fetch_optional(&self.db.pool)
            .await?;
        Ok(status.map(|(status,)| status))
    }

    pub async fn append_event(
        &self,
        run_id: Uuid,
        kind: &str,
        payload: serde_json::Value,
    ) -> Result<()> {
        let (next,): (i64,) =
            sqlx::query_as("select coalesce(max(seq), 0) + 1 from run_events where run_id = ?")
                .bind(run_id)
                .fetch_one(&self.db.pool)
                .await?;
        sqlx::query("insert or ignore into run_events (id, run_id, seq, kind, payload, created_at) values (?, ?, ?, ?, ?, ?)")
            .bind(Uuid::now_v7())
            .bind(run_id)
            .bind(next)
            .bind(kind)
            .bind(payload.to_string())
            .bind(crate::db::now_rfc3339())
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Records what a run reported and moves its task on from there.
    /// What a run recorded through MCP's turn-result tools; `None` when it
    /// recorded nothing.
    pub async fn turn_result(&self, run_id: Uuid) -> Result<Option<TurnResult>> {
        Ok(sqlx::query_as(
            "select verdict, question, commit_title, repo_id, repo_reason, split from run_turn_results where run_id = ?",
        )
        .bind(run_id)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// Whether `run` was created before the server that dropped the text
    /// markers first started: an old runner may still be finishing it, and
    /// what that runner read from the closing message is honoured once.
    async fn legacy_marker_run(&self, run: &Run) -> Result<bool> {
        let cutover: Option<String> =
            sqlx::query_scalar("select value from meta where key = 'marker_cutover_at'")
                .fetch_optional(&self.db.pool)
                .await?;
        let created: Option<String> =
            sqlx::query_scalar("select created_at from runs where id = ?")
                .bind(run.id)
                .fetch_optional(&self.db.pool)
                .await?;
        let parse = |at: &str| chrono::DateTime::parse_from_rfc3339(at).ok();
        Ok(
            match (
                cutover.as_deref().and_then(parse),
                created.as_deref().and_then(parse),
            ) {
                (Some(cutover), Some(created)) => created < cutover,
                _ => false,
            },
        )
    }

    /// Records the instant this server, which reads no text markers, first
    /// started. Kept for one release; see `legacy_marker_run`.
    pub async fn record_marker_cutover(&self) -> Result<()> {
        sqlx::query("insert or ignore into meta (key, value) values ('marker_cutover_at', ?)")
            .bind(crate::db::now_rfc3339())
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    #[expect(
        clippy::too_many_lines,
        reason = "longer than the limit when it was set; split it"
    )]
    pub async fn complete_run(&self, run_id: Uuid, mut payload: RunCompletion) -> Result<Run> {
        let run = self.run(run_id).await?;
        // What the run used is kept whatever happens below: a completion the
        // server then fails to process still measured the host.
        self.record_resources(
            run_id,
            payload.peak_memory_bytes,
            payload.cpu_cores,
            payload.disk_growth_bytes,
            payload.resource_scope.as_deref(),
            (payload.peak_process_bytes, payload.cores_allowed),
        )
        .await?;
        if let Some(sandbox) = payload.sandbox.as_deref() {
            sqlx::query("update runs set sandbox = ? where id = ?")
                .bind(sandbox)
                .bind(run_id)
                .execute(&self.db.pool)
                .await?;
        }
        // A person cancelled it: the runner's report of the killed agent (exit 143
        // and its last output) must not turn the cancel into a failure.
        if run.status_enum() == RunStatus::Cancelled {
            return Ok(run);
        }
        // How the turn ended is what it recorded through the tools, and
        // nothing else. Only a run an old runner started before the upgrade
        // may still carry what that runner read out of its closing message.
        match self.turn_result(run_id).await? {
            Some(result) if result.question.is_some() => {
                payload.question = result.question;
                payload.verdict = None;
            }
            Some(result) if result.verdict.is_some() => {
                payload.verdict = result.verdict;
                payload.question = None;
            }
            _ if self.legacy_marker_run(&run).await? => {}
            _ => {
                payload.verdict = None;
                payload.question = None;
            }
        }
        let issue = self.issue(run.issue_id).await?;
        let status = RunStatus::parse(&payload.status)
            .ok_or_else(|| anyhow!("unknown run status {}", payload.status))?;

        // What the agent said when it finished, trimmed to a length a person will
        // read. Kept on the run, shown as a comment, handed to the next turn.
        let summary: Option<String> = {
            let body = payload.body.trim();
            let mut text: String = body.chars().take(SUMMARY_CHARS).collect();
            let dropped = body.chars().count().saturating_sub(SUMMARY_CHARS);
            if dropped > 0 {
                text.push_str(&format!(
                    "\n\n[summary trimmed: {dropped} characters dropped]"
                ));
            }
            (!text.is_empty()).then_some(text)
        };

        // A plan is the turn's work, so it counts as saying something.
        let plan = payload
            .plan
            .as_deref()
            .filter(|plan| !plan.trim().is_empty());

        // The runner reports the paths it saw; the diff is the fallback because a
        // runner that crashed before naming them still left a patch behind.
        let changed_paths = if payload.changed_paths.is_empty() {
            diff::summarize(&payload.diff).files
        } else {
            payload.changed_paths.clone()
        };
        let verdict = diff::classify(&payload.diff);
        let diff_sha = sha256_hex(payload.diff.as_bytes());
        let artifact_dir = std::path::Path::new(&run.artifact_dir);
        std::fs::create_dir_all(artifact_dir)?;
        std::fs::write(artifact_dir.join("diff.patch"), &payload.diff)?;
        let usage = self.run_usage(&run, payload.transcript.as_deref()).await;
        let (tokens_in, tokens_out) = (usage.input_total(), usage.output);

        let mut flags = verdict.flags.clone();
        if payload.artifact_limit_hit {
            flags.push(RunFlag::ArtifactLimit);
        }
        let flags_json =
            serde_json::to_string(&flags.iter().map(|f| f.as_str()).collect::<Vec<_>>())?;

        let mut final_status = status;
        let mut error = payload.error.clone();

        // A run that changed nothing did no work. pi exits 0 even when its provider
        // rejected the model, so "the process ended" is not evidence that the turn ran;
        // without this, the issue sits at tests_in_progress offering a suite to freeze
        // that was never written.
        let asked = payload
            .question
            .as_deref()
            .is_some_and(|question| !question.trim().is_empty());
        let answered = payload
            .verdict
            .as_deref()
            .is_some_and(|verdict| !verdict.trim().is_empty());
        // A turn that recorded no result owed one. If it did nothing at all,
        // or its harness never reached the model, it failed. Otherwise it did
        // something, and a 44-minute review that forgot its tool call is still
        // a review: it is not failed and not guessed at; its message is posted
        // and a person decides what it meant.
        let planned = plan.is_some();
        let owed = final_status == RunStatus::Succeeded && !asked && !answered;
        let silent = owed && changed_paths.is_empty() && summary.is_none() && !planned;
        let parked = owed && !silent && adapter_failure(&payload).is_none();
        if owed && !parked {
            final_status = RunStatus::Failed;
            error = Some(match adapter_failure(&payload) {
                Some(reason) => format!(
                    "the agent changed no files: {reason}. Nothing was run for this turn, so the issue stays where it is; fix the agent in Settings and retry."
                ),
                None if run.repo_id.is_none() => "the agent said nothing. A task with no repository reports its work in the closing message, so a silent turn did no work; check its transcript in the run log, then retry.".to_string(),
                None => "the agent changed no files and said nothing. A turn that edits nothing did no work; check its transcript in the run log, then retry.".to_string(),
            });
        }
        // A decision model connected reads the closing message of a turn that
        // recorded nothing. Its reading is shown to the person as a
        // suggestion; it never moves the task.
        let reading = match summary.as_deref() {
            Some(text) if parked => self.read_turn(&run, text, changed_paths.len()).await,
            _ => None,
        };

        if final_status == RunStatus::Succeeded && payload.artifact_limit_hit {
            final_status = RunStatus::Failed;
            error = Some(format!(
                "the run wrote more than {} MB of artifacts and was stopped",
                hulahoop_core::ARTIFACT_LIMIT_BYTES / (1024 * 1024)
            ));
        }

        let finished = Utc::now().to_rfc3339();
        sqlx::query(
            "update runs set status = ?, exit_code = ?, error = ?, diff_sha = ?, flags = ?,
                changed_paths = ?, head_revision = coalesce(?, head_revision),
                commit_name = ?, commit_email = ?, tokens_in = ?, tokens_out = ?,
                summary = ?, finished_at = ? where id = ?",
        )
        .bind(final_status.as_str())
        .bind(payload.exit_code)
        .bind(&error)
        .bind(&diff_sha)
        .bind(&flags_json)
        .bind(serde_json::to_string(&changed_paths)?)
        .bind(&payload.commit)
        .bind(&payload.commit_name)
        .bind(&payload.commit_email)
        .bind(tokens_in)
        .bind(tokens_out)
        .bind(summary.as_deref())
        .bind(&finished)
        .bind(run_id)
        .execute(&self.db.pool)
        .await?;
        // Whoever watches the run live sees the diff it finished with, and
        // learns from `live: false` that nothing more is coming.
        self.publish_diff(run_id);
        let category_reason = if final_status == RunStatus::TimedOut {
            Some("timed out")
        } else {
            error.as_deref()
        };
        persist_run_metrics(&self.db, &run, &usage, category_reason).await?;
        // Why it failed, as a decision model reads the error, when one is
        // connected and sure. The keyword match above stays as the fallback
        // and is recorded beside the model's answer. A timeout needs no
        // reading, and a cancelled run never gets here.
        if final_status == RunStatus::Failed {
            if let Some(reason) = category_reason {
                let keyword: Option<String> =
                    sqlx::query_scalar("select failure_category from runs where id = ?")
                        .bind(run_id)
                        .fetch_optional(&self.db.pool)
                        .await?
                        .flatten();
                // A run the host or the server cut short is not a question for a
                // model: its category keeps it out of the run cap.
                let lost = keyword.as_deref() == Some("runner");
                let read = if lost {
                    None
                } else {
                    self.read_failure(&run, reason, keyword.as_deref()).await
                };
                if let Some(category) = read {
                    sqlx::query("update runs set failure_category = ? where id = ?")
                        .bind(&category)
                        .bind(run_id)
                        .execute(&self.db.pool)
                        .await?;
                }
            }
        }
        // What a turn *was* is read from what it did. A turn that recorded a
        // verdict judged the work before it; anything else is work, and
        // its commit becomes the head the next turn starts from and the pull
        // request carries. Who the agent is decides none of this.
        //
        // A verdict is only a review when there is something behind the turn to
        // judge: the first turn of a status has no work before it, so its
        // verdict is a statement about its own work, and the task moves on.
        let judged = matches!(
            payload.verdict.as_deref(),
            Some("approved") | Some("changes_requested")
        ) && self.run_under_review(&issue, Some(run.id)).await.is_ok();

        // An agent that worked and said nothing leaves the next turn guessing. Its
        // closing message is the handover, so it is shown where a person reads the
        // task and handed to whoever works it next. A judgement is not a handover:
        // it is stored as the review it was, in the words the reviewer wrote. For
        // the same reason a review never writes the plan: it judges the plan, it
        // does not replace it.
        let plan_line = match plan.filter(|_| final_status == RunStatus::Succeeded && !judged) {
            Some(content) => {
                let author = self
                    .author_name("agent", Some(&run.agent_id.to_string()))
                    .await?;
                let stored = self
                    .store_plan(&issue, content.to_string(), author, true)
                    .await?;
                Some(format!(
                    "Plan: {} (open it among the task's artifacts)",
                    stored.title
                ))
            }
            None => None,
        };
        if !judged && final_status == RunStatus::Succeeded {
            let comment = match (summary.as_deref(), plan_line) {
                (Some(text), Some(line)) => Some(format!("{text}\n\n{line}")),
                (Some(text), None) => Some(text.to_string()),
                (None, line) => line,
            };
            if let Some(text) = comment.as_deref() {
                self.comment_on_run(
                    run.issue_id,
                    hulahoop_core::AuthorType::Agent,
                    Some(&run.agent_id.to_string()),
                    text,
                    false,
                    Some(run.id),
                )
                .await?;
            }
        }

        if let Some(question) = payload.question.as_deref().filter(|q| !q.trim().is_empty()) {
            // A turn that had to choose a repository and asked instead leaves
            // the list beside its question, for the person who answers.
            let choosing = self.open_repository_choice(&issue).await?;
            let question = if choosing.is_empty() {
                question.to_string()
            } else {
                format!(
                    "{question}\n\nThe repositories of this project:\n{}",
                    crate::repo_choice::repository_lines(&choosing)
                )
            };
            self.comment_on_run(
                run.issue_id,
                hulahoop_core::AuthorType::Agent,
                Some(&run.agent_id.to_string()),
                &question,
                true,
                Some(run.id),
            )
            .await?;
            // A turn can change the work and still ask something. What it changed
            // is the newest head all the same: the reviewer judges it, the pull
            // request shows it, whatever the person answers.
            if !judged && final_status == RunStatus::Succeeded {
                self.publish_head(&issue, &run, payload.commit.as_deref())
                    .await?;
            }
            self.transition(run.issue_id, IssueEvent::Blocked).await?;
            return self.run(run_id).await;
        }

        if parked && final_status == RunStatus::Succeeded {
            // The closing message is already on the task, just above this note.
            // What a turn changed is the newest head all the same.
            self.publish_head(&issue, &run, payload.commit.as_deref())
                .await?;
            let agent = self
                .author_name("agent", Some(&run.agent_id.to_string()))
                .await?;
            let note = waiting_note(
                &agent,
                payload.reminded,
                summary.is_some(),
                reading.as_ref(),
            );
            self.comment(
                run.issue_id,
                hulahoop_core::AuthorType::Server,
                None,
                &note,
                true,
            )
            .await?;
            self.transition(run.issue_id, IssueEvent::Blocked).await?;
            return self.run(run_id).await;
        }

        if judged {
            if final_status == RunStatus::Succeeded {
                let verdict = self.record_review(&issue, &run, &payload).await?;
                // A rejection keeps the task in its status and starts the round
                // again: the document's first agent reworks, the reviewer judges
                // the new head. `Turns:` is what stops the loop.
                if verdict == "approved" {
                    if !self.settle_repository(&issue, &run).await? {
                        return self.run(run_id).await;
                    }
                    self.advance_after_turn(run.issue_id, run.agent_id).await?;
                } else {
                    self.hand_back_for_rework(run.issue_id).await?;
                }
            } else {
                // A review that never finished judged nothing, so the task waits
                // for a person or a retry.
                let _ = self.transition(run.issue_id, IssueEvent::CancelRun).await;
            }
        } else {
            match final_status {
                RunStatus::Succeeded => {
                    self.publish_head(&issue, &run, payload.commit.as_deref())
                        .await?;
                    // Where the work goes next is the document's decision, not a
                    // constant in here: take the status's first move. A move into
                    // review is what earns a pull request — everything else is just
                    // the next step of the flow, and the run that lands there is the
                    // one a reviewer will be shown.
                    // The turn is spent. If the status names another agent who has
                    // not worked it yet, the task stays here and the queue moves on;
                    // only a status nobody is owed a turn in hands the task over.
                    // A turn that had to choose a repository hands over only
                    // with one.
                    if !self.settle_repository(&issue, &run).await? {
                        return self.run(run_id).await;
                    }
                    self.advance_after_turn(run.issue_id, run.agent_id).await?;
                }
                _ => {
                    // A failed attempt leaves the task where it is so the human, or
                    // a retry, decides what happens next.
                    let _ = self.transition(run.issue_id, IssueEvent::CancelRun).await;
                }
            }
        }

        self.run(run_id).await
    }

    /// Runs the task has used since a person last allowed more. Failed runs
    /// count, across every agent, but a run cancelled by a person or lost to the
    /// runner or the server was not an attempt at the work and does not.
    pub async fn runs_since_cap(&self, issue: &Issue) -> Result<i64> {
        let (count,): (i64,) = sqlx::query_as(
            "select count(*) from runs where issue_id = ? and created_at >= ? and status != 'cancelled' and coalesce(failure_category, '') != 'runner'",
        )
        .bind(issue.id)
        .bind(cap_cleared_since(issue))
        .fetch_one(&self.db.pool)
        .await?;
        Ok(count)
    }

    /// The runs `runs_since_cap` leaves out: `(cancelled by a person, lost to the
    /// runner or the server)`. A cancelled run counts as cancelled only.
    pub async fn runs_excluded_from_cap(&self, issue: &Issue) -> Result<(i64, i64)> {
        let (cancelled, runner): (i64, i64) = sqlx::query_as(
            "select coalesce(sum(status = 'cancelled'), 0), coalesce(sum(status != 'cancelled' and failure_category = 'runner'), 0) from runs where issue_id = ? and created_at >= ?",
        )
        .bind(issue.id)
        .bind(cap_cleared_since(issue))
        .fetch_one(&self.db.pool)
        .await?;
        Ok((cancelled, runner))
    }

    /// A person allows another round of runs. The count starts again, and the
    /// agent the workflow was waiting on starts now instead of on the next
    /// event, which may never come.
    pub async fn clear_run_cap(&self, issue_id: Uuid) -> Result<Issue> {
        let now = crate::db::now_rfc3339();
        sqlx::query("update issues set run_cap_cleared_at = ?, updated_at = ? where id = ?")
            .bind(&now)
            .bind(&now)
            .bind(issue_id)
            .execute(&self.db.pool)
            .await?;
        let issue = self.issue(issue_id).await?;
        Box::pin(self.dispatch_if_agent_owns(&issue)).await?;
        self.issue(issue_id).await
    }

    /// A review asked for changes: everybody in the status is owed a turn again,
    /// in the document's order, and the first of them starts now.
    pub(super) async fn hand_back_for_rework(&self, issue_id: Uuid) -> Result<()> {
        sqlx::query("update issues set turn_served = '[]' where id = ?")
            .bind(issue_id)
            .execute(&self.db.pool)
            .await?;
        let issue = self.issue(issue_id).await?;
        if let Err(error) = Box::pin(self.dispatch_if_agent_owns(&issue)).await {
            let _ = self
                .comment(
                    issue_id,
                    hulahoop_core::AuthorType::Server,
                    None,
                    &format!(
                        "the review asked for changes, but the rework could not start: {error}"
                    ),
                    false,
                )
                .await;
        }
        Ok(())
    }

    /// What happens when a turn is spent and the work is not blocked: the status
    /// hands over to the next agent it names, or to the first move the document
    /// declares out of it. A handover into review is what earns a pull request,
    /// and the reviewer is shown the run that put it there.
    async fn advance_after_turn(&self, issue_id: Uuid, agent_id: Uuid) -> Result<()> {
        let issue = self.issue(issue_id).await?;
        let _ = self.mark_served(&issue, agent_id).await;
        let issue = self.issue(issue_id).await?;
        if let Some(next) = self.next_turn_agent(&issue).await? {
            if let Err(error) = Box::pin(self.dispatch_if_agent_owns(&issue)).await {
                let _ = self
                    .comment(
                        issue.id,
                        hulahoop_core::AuthorType::Server,
                        None,
                        &format!("the next agent could not start: {error}"),
                        false,
                    )
                    .await;
                return Ok(());
            }
            self.block_if_stalled(issue_id, agent_id, &next).await?;
            return Ok(());
        }
        let target = self
            .workflow_handoff(issue.workspace_id, issue.status_enum())
            .await?
            .unwrap_or(IssueStatus::InReview);
        if target == IssueStatus::InReview {
            // A repo-less task publishes no heads; its newest finished turn is
            // the work a reviewer reads.
            let query = if issue.repo_id.is_some() {
                "update issues set current_run_id = (select id from runs where issue_id = ? and status = 'succeeded' and head_bookmark is not null order by created_at desc limit 1) where id = ?"
            } else {
                "update issues set current_run_id = (select id from runs where issue_id = ? and status = 'succeeded' order by created_at desc limit 1) where id = ?"
            };
            sqlx::query(query)
                .bind(issue_id)
                .bind(issue_id)
                .execute(&self.db.pool)
                .await?;
        }
        // Moving into In review opens the pull request (`move_to`).
        self.move_to(issue_id, target).await?;
        Ok(())
    }

    /// A handover that started nobody leaves the task idle in a status agents
    /// own, with nothing on the board to say so. Waiting helps nobody, so the
    /// task goes to a person with the reason. The usual case: a rework that
    /// changed nothing, handing the reviewer the head it already judged.
    /// Records the work a turn published as the task's newest head.
    async fn publish_head(&self, issue: &Issue, run: &Run, commit: Option<&str>) -> Result<()> {
        if commit.is_some() {
            let bookmark = format!("issue/{}/head/{}", issue.id, run.attempt);
            // The revision is what the reviewer and the pull request point at, so
            // it is recorded with the bookmark that names it. A turn that changed
            // nothing published nothing, and its base stays the head the work is
            // actually on.
            sqlx::query("update runs set head_bookmark = ?, head_revision = coalesce(?, head_revision) where id = ?")
                .bind(&bookmark)
                .bind(commit)
                .bind(run.id)
                .execute(&self.db.pool)
                .await?;
            // An open pull request follows the work: a rework that publishes a new
            // head pushes it there, so what a person reads and merges is never an
            // older version.
            let issue = self.issue(issue.id).await?;
            if issue.pr_number.is_some() {
                self.ensure_pull_request(&issue).await?;
            }
        }
        // The newest work is what the next reviewer judges and what a pull request
        // shows. Without this the task keeps pointing at the head from its last
        // trip through review: the reviewer would judge stale work, or be held
        // back as having judged it.
        if commit.is_some() || issue.repo_id.is_none() {
            sqlx::query("update issues set current_run_id = ? where id = ?")
                .bind(run.id)
                .bind(issue.id)
                .execute(&self.db.pool)
                .await?;
        }
        Ok(())
    }

    async fn block_if_stalled(&self, issue_id: Uuid, agent_id: Uuid, next: &str) -> Result<()> {
        let issue = self.issue(issue_id).await?;
        if issue.status_enum() == IssueStatus::Blocked || issue.status_enum().is_terminal() {
            return Ok(());
        }
        let live: Option<(Uuid,)> = sqlx::query_as(
            "select id from runs where issue_id = ? and status in ('queued', 'running')",
        )
        .bind(issue_id)
        .fetch_optional(&self.db.pool)
        .await?;
        if live.is_some() {
            return Ok(());
        }
        let finished: String = sqlx::query_scalar("select name from agents where id = ?")
            .bind(agent_id)
            .fetch_optional(&self.db.pool)
            .await?
            .unwrap_or_else(|| "The last agent".to_string());
        let next = next.trim().trim_start_matches('@');
        let judged = match (
            issue.current_run_id,
            self.agent_for_name(issue.workspace_id, Some(next)).await?,
        ) {
            (Some(head), Some(judge)) => sqlx::query_scalar::<_, String>(
                "select reviews.verdict from reviews join runs on runs.id = reviews.reviewer_run_id
                  where reviews.reviewed_run_id = ? and runs.agent_id = ?
                  order by reviews.created_at desc limit 1",
            )
            .bind(head)
            .bind(judge)
            .fetch_optional(&self.db.pool)
            .await?,
            _ => None,
        };
        let reason = match judged.as_deref() {
            Some("changes_requested") => format!(
                "{finished} finished without changing the work {next} already reviewed, so {next} has nothing new to judge and its change request is still open."
            ),
            Some(_) => format!(
                "{finished} finished without changing the work {next} already reviewed, so {next} has nothing new to judge."
            ),
            None => format!("The workflow names {next} next, but no turn started."),
        };
        self.comment(
            issue_id,
            hulahoop_core::AuthorType::Server,
            None,
            &format!("{reason} Somebody has to look at it."),
            // Pinned, so the blocked task shows why it stopped instead of
            // waiting on a question nobody asked.
            true,
        )
        .await?;
        self.move_to(issue_id, IssueStatus::Blocked).await?;
        Ok(())
    }

    /// The pull request the work needs, carrying its newest head.
    ///
    /// A review that approves is the moment the work is ready for a person to read
    /// on GitHub, so approval opens the pull request even when the task stays in its
    /// column. Once it is open, every newer published head is pushed to the same
    /// pull request. The turn named is the newest one that published a head: a
    /// reviewer publishes none, and naming it asks the runner to push a branch that
    /// does not exist.
    pub(super) async fn ensure_pull_request(&self, issue: &Issue) -> Result<()> {
        // A task with no repository has nothing to push and nowhere to open a
        // pull request; the transition is the whole handover.
        let Some(repo_id) = issue.repo_id else {
            return Ok(());
        };
        // One push at a time: a job pushes the head it was queued with, and its
        // completion asks again, so a head published meanwhile follows it.
        let pending: i64 = sqlx::query_scalar(
            "select count(*) from runner_jobs
              where issue_id = ? and kind = 'open_pr' and status in ('queued', 'running')",
        )
        .bind(issue.id)
        .fetch_one(&self.db.pool)
        .await?;
        if pending > 0 {
            return Ok(());
        }
        let pushed: Option<String> = sqlx::query_scalar(
            "select json_extract(payload, '$.run_id') from runner_jobs
              where issue_id = ? and kind = 'open_pr' and status = 'succeeded'
              order by created_at desc limit 1",
        )
        .bind(issue.id)
        .fetch_optional(&self.db.pool)
        .await?
        .flatten();
        let head: Option<Uuid> = sqlx::query_scalar(
            "select id from runs
              where issue_id = ? and status = 'succeeded' and head_bookmark is not null
              order by created_at desc limit 1",
        )
        .bind(issue.id)
        .fetch_optional(&self.db.pool)
        .await?;
        let Some(run_id) = head else {
            self.comment(
                issue.id,
                hulahoop_core::AuthorType::Server,
                None,
                "no turn published a head, so there is nothing to open a pull request from.",
                false,
            )
            .await?;
            return Ok(());
        };
        if pushed.as_deref() == Some(run_id.to_string().as_str()) {
            return Ok(());
        }
        self.queue_job(
            repo_id,
            Some(issue.id),
            "open_pr",
            serde_json::json!({ "run_id": run_id }),
        )
        .await?;
        Ok(())
    }

    /// The agent whose head became the pull request links it on the task, with
    /// what it did, so a person reading the thread finds the PR where the work
    /// was discussed. Posted once per pull request number.
    async fn announce_pull_request(
        &self,
        issue_id: Uuid,
        run_id: Option<Uuid>,
        number: i64,
        url: Option<&str>,
    ) -> Result<()> {
        let headline = match url {
            Some(url) => format!("Opened pull request #{number}: {url}"),
            None => format!("Opened pull request #{number}"),
        };
        let already: i64 = sqlx::query_scalar(
            "select count(*) from comments where issue_id = ? and body like ? || '%'",
        )
        .bind(issue_id)
        .bind(format!("Opened pull request #{number}"))
        .fetch_one(&self.db.pool)
        .await?;
        if already > 0 {
            return Ok(());
        }
        let run = match run_id {
            Some(id) => self.run(id).await.ok(),
            None => None,
        };
        let summary = run
            .as_ref()
            .and_then(|run| run.summary.as_deref())
            .map(str::trim)
            .filter(|summary| !summary.is_empty());
        let body = match summary {
            Some(summary) => format!("{headline}\n\n{summary}"),
            None => headline,
        };
        match run {
            Some(run) => {
                self.comment_on_run(
                    issue_id,
                    hulahoop_core::AuthorType::Agent,
                    Some(&run.agent_id.to_string()),
                    &body,
                    false,
                    Some(run.id),
                )
                .await?;
            }
            None => {
                self.comment(
                    issue_id,
                    hulahoop_core::AuthorType::Server,
                    None,
                    &body,
                    false,
                )
                .await?;
            }
        }
        Ok(())
    }

    async fn record_review(
        &self,
        issue: &Issue,
        run: &Run,
        payload: &RunCompletion,
    ) -> Result<String> {
        // A reviewer that says nothing reviewed nothing; treat silence as a
        // request for changes so the issue cannot advance on a missing verdict.
        let verdict = payload
            .verdict
            .clone()
            .unwrap_or_else(|| "changes_requested".to_string());
        let reviewed_run_id = self.run_under_review(issue, Some(run.id)).await?;

        sqlx::query(
            "insert into reviews (id, issue_id, reviewed_run_id, reviewer_run_id, verdict, body, created_at)
             values (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(Uuid::now_v7())
        .bind(issue.id)
        .bind(reviewed_run_id)
        .bind(run.id)
        .bind(&verdict)
        .bind(&payload.body)
        .bind(crate::db::now_rfc3339())
        .execute(&self.db.pool)
        .await?;

        // The pull request exists before the review does, so the verdict is posted
        // where a human reads it, not only inside Hulahoop.
        if let (Some(number), Some(repo_id)) = (issue.pr_number, issue.repo_id) {
            self.queue_job(
                repo_id,
                Some(issue.id),
                "review_pr",
                serde_json::json!({
                    "number": number,
                    "verdict": verdict,
                    "body": payload.body,
                }),
            )
            .await?;
        }

        if verdict == "approved" {
            // Approval is advice the human reads; it does not move the task, and it
            // does put the work where the person reads it: the pull request.
            self.ensure_pull_request(issue).await?;
        } else {
            self.comment_on_run(
                issue.id,
                hulahoop_core::AuthorType::Agent,
                Some(&run.agent_id.to_string()),
                &format!("Reviewer requested changes:\n\n{}", payload.body),
                false,
                Some(run.id),
            )
            .await?;
            let _ = self.transition(issue.id, IssueEvent::RequestChanges).await;
        }
        Ok(verdict)
    }

    /// Records what a runner job reported and applies what its kind changes: a
    /// fetch moves the repository's base revision, a pull request job stores the
    /// number it opened, and so on. A cleanup has nothing to record.
    #[expect(
        clippy::too_many_lines,
        reason = "longer than the limit when it was set; split it"
    )]
    pub async fn complete_job(
        &self,
        job_id: Uuid,
        payload: serde_json::Value,
        error: Option<String>,
    ) -> Result<()> {
        let job: RunnerJob = sqlx::query_as("select * from runner_jobs where id = ?")
            .bind(job_id)
            .fetch_optional(&self.db.pool)
            .await?
            .ok_or_else(|| anyhow!("job {job_id} not found"))?;

        let status = if error.is_some() {
            "failed"
        } else {
            "succeeded"
        };
        let mut tx = self.db.pool.begin().await?;
        let updated = sqlx::query("update runner_jobs set status = ?, result = ?, error = ?, finished_at = ? where id = ? and status = 'running'")
            .bind(status)
            .bind(payload.to_string())
            .bind(&error)
            .bind(crate::db::now_rfc3339())
            .bind(job_id)
            .execute(&mut *tx)
            .await?;
        if updated.rows_affected() == 0 {
            return Ok(());
        }
        if job.kind == "lumi" {
            let job_payload: serde_json::Value =
                serde_json::from_str(&job.payload).unwrap_or(serde_json::Value::Null);
            self.lumi_complete(job_id, &job_payload, &payload, error.as_deref(), &mut tx)
                .await?;
        }
        tx.commit().await?;

        match job.kind.as_str() {
            "fetch" => {
                if let (Some(revision), Some(job_repo)) = (
                    payload.get("base_revision").and_then(|v| v.as_str()),
                    job.repo_id,
                ) {
                    // A fetch never moves the base back. A remote that is
                    // behind the base the runner compared with keeps it, and so
                    // does a base that changed while the fetch ran (a landing
                    // recorded in between): the fetch only knew the older one.
                    let behind = payload
                        .get("behind")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    let compared_with = payload
                        .get("compared_with")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default();
                    sqlx::query(
                        "update repos set base_revision = case
                           when ? or coalesce(base_revision, '') != ? then base_revision
                           else ? end,
                           fetched_at = ? where id = ?",
                    )
                    .bind(behind)
                    .bind(compared_with)
                    .bind(revision)
                    .bind(crate::db::now_rfc3339())
                    .bind(job_repo)
                    .execute(&self.db.pool)
                    .await?;
                    let readme = payload.get("readme_line").and_then(|v| v.as_str());
                    self.seed_description(job_repo, readme).await?;
                }
            }
            "land" => self.landed(&job, &payload, error.as_deref()).await?,
            "preflight" => {
                if let (Some(agent_id), Some(ok), Some(detail), Some(job_repo)) = (
                    payload
                        .get("agent_id")
                        .and_then(|v| v.as_str())
                        .and_then(|raw| Uuid::parse_str(raw).ok()),
                    payload.get("ok").and_then(|v| v.as_bool()),
                    payload.get("detail").and_then(|v| v.as_str()),
                    job.repo_id,
                ) {
                    sqlx::query(
                        "insert into agent_preflight (agent_id, repo_id, ok, detail, checked_at)
                         values (?, ?, ?, ?, ?)
                         on conflict(agent_id, repo_id) do update set ok = excluded.ok, detail = excluded.detail, checked_at = excluded.checked_at",
                    )
                    .bind(agent_id)
                    .bind(job_repo)
                    .bind(ok)
                    .bind(detail)
                    .bind(crate::db::now_rfc3339())
                    .execute(&self.db.pool)
                    .await?;
                    // A task that was waiting on this probe can start now. Without
                    // this, an agent saved a minute after a task was planned leaves
                    // that task sitting in a status it is supposed to work.
                    if ok {
                        self.retry_owed_turns(job_repo, agent_id).await?;
                    }
                }
            }
            "open_pr" | "review_pr" | "watch_checks" if error.is_some() => {
                let error = error.as_deref().unwrap_or_default();
                if let (Some(issue_id), Some(body)) =
                    (job.issue_id, failed_github_job_comment(&job.kind, error))
                {
                    self.comment(
                        issue_id,
                        hulahoop_core::AuthorType::Server,
                        None,
                        &body,
                        false,
                    )
                    .await?;
                }
                if job.kind == "open_pr" {
                    self.request_pull_sync(job.repo_id);
                }
            }
            "open_pr" => {
                // The pull request exists on GitHub's side, so its number comes back
                // from the runner: without it the task cannot link the pull request a
                // person reads, and a merge has to fall back to the run's own head.
                if let (Some(number), Some(issue_id)) = (
                    payload.get("pr_number").and_then(|v| v.as_i64()),
                    job.issue_id,
                ) {
                    let before = self.issue(issue_id).await?.pr_number;
                    sqlx::query(
                        "update issues set pr_number = ?, pr_url = ?, pr_branch = ? where id = ?",
                    )
                    .bind(number)
                    .bind(payload.get("pr_url").and_then(|v| v.as_str()))
                    .bind(payload.get("pr_branch").and_then(|v| v.as_str()))
                    .bind(issue_id)
                    .execute(&self.db.pool)
                    .await?;
                    // A rework pushes to the same pull request; only a new one
                    // is news worth a comment.
                    if before != Some(number) {
                        let run_id = payload
                            .get("run_id")
                            .and_then(|v| v.as_str())
                            .and_then(|raw| Uuid::parse_str(raw).ok());
                        let url = payload.get("pr_url").and_then(|v| v.as_str());
                        self.announce_pull_request(issue_id, run_id, number, url)
                            .await?;
                    } else if let Some(repo_id) = job.repo_id {
                        // The rework answers whoever asked for changes; GitHub
                        // keeps their request in force until they review again.
                        if let Err(error) = self.ask_for_review_again(repo_id, number).await {
                            tracing::warn!(%issue_id, number, "asking for review again: {error:#}");
                        }
                    }
                    let issue = self.issue(issue_id).await?;
                    self.ensure_pull_request(&issue).await?;
                }
                // The pull request list should show the new or updated pull
                // request without waiting for the next scheduled sync.
                self.request_pull_sync(job.repo_id);
            }
            _ => {}
        }
        Ok(())
    }

    /// Records how a landing (a merge without a pull request) went. Once the
    /// remote has the merged head it becomes the repository's base, so the next
    /// task starts on top of it. A landing that failed leaves the base where it
    /// was and says why on the task, since the merge is then only in Hulahoop.
    async fn landed(
        &self,
        job: &RunnerJob,
        payload: &serde_json::Value,
        error: Option<&str>,
    ) -> Result<()> {
        let revision = payload.get("base_revision").and_then(|v| v.as_str());
        match (error, revision, job.repo_id) {
            (None, Some(revision), Some(repo_id)) => {
                sqlx::query("update repos set base_revision = ? where id = ?")
                    .bind(revision)
                    .bind(repo_id)
                    .execute(&self.db.pool)
                    .await?;
            }
            _ => {
                if let Some(issue_id) = job.issue_id {
                    let reason = error.unwrap_or("the runner reported no landed revision");
                    let mut body = format!(
                        "The merge could not be pushed to the repository: {reason}. \
                         The base branch there is unchanged; land the work by hand or rework the task."
                    );
                    if let Some(note) = error.and_then(missing_permission_note) {
                        body.push(' ');
                        body.push_str(&note);
                    }
                    self.comment(
                        issue_id,
                        hulahoop_core::AuthorType::Server,
                        None,
                        &body,
                        false,
                    )
                    .await?;
                }
            }
        }
        Ok(())
    }

    pub async fn claim_job(&self, lumi: bool) -> Result<Option<RunnerJob>> {
        let candidate: Option<RunnerJob> = sqlx::query_as(
            // A cleanup waits while a run of its task is still live or was just
            // cancelled, so a turn never loses its checkout halfway; and the
            // cleanup of a finished task waits for the task to be finished.
            // Forgetting a mirror waits for every live run of the repository,
            // whose checkouts are workspaces of it.
            "select * from runner_jobs where status = 'queued' and (kind = 'lumi') = ?
               and not (kind = 'forget_mirror' and exists (
                 select 1 from runs where runs.repo_id = runner_jobs.repo_id
                   and runs.status in ('queued', 'running')))
               and not (kind = 'cleanup' and (
                 exists (
                   select 1 from runs where runs.issue_id = runner_jobs.issue_id
                     and (runs.status in ('queued', 'running')
                       or (runs.status = 'cancelled' and runs.finished_at > ?)))
                 or (json_extract(payload, '$.reason') is not ?
                   and not exists (
                     select 1 from issues where issues.id = runner_jobs.issue_id
                       and issues.status in ('done', 'cancelled')))))
             order by created_at limit 1",
        )
        .bind(lumi)
        .bind((Utc::now() - chrono::Duration::seconds(CLEANUP_AFTER_CANCEL_SECS)).to_rfc3339())
        .bind(CLEANUP_MOVED)
        .fetch_optional(&self.db.pool)
        .await?;
        let Some(job) = candidate else {
            return Ok(None);
        };
        let updated = sqlx::query(
            "update runner_jobs set status = 'running', claimed_at = ? where id = ? and status = 'queued'",
        )
        .bind(crate::db::now_rfc3339())
        .bind(job.id)
        .execute(&self.db.pool)
        .await?;
        if updated.rows_affected() == 0 {
            return Ok(None);
        }
        sqlx::query_as::<_, RunnerJob>("select * from runner_jobs where id = ?")
            .bind(job.id)
            .fetch_optional(&self.db.pool)
            .await
            .map_err(Into::into)
    }
}

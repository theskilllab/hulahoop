//! Tasks: reading them, moving them through the workflow, deciding whose turn it
//! is, their checkout and their comments.

use super::*;

impl Engine {
    pub async fn issue(&self, id: Uuid) -> Result<Issue> {
        sqlx::query_as::<_, Issue>("select * from issues where id = ?")
            .bind(id)
            .fetch_optional(&self.db.pool)
            .await?
            .ok_or_else(|| anyhow!("issue {id} not found"))
    }

    pub async fn transition(&self, issue_id: Uuid, event: IssueEvent) -> Result<Issue> {
        self.transition_as(issue_id, event, None).await
    }

    /// [`Self::transition`] on behalf of a person, who is recorded on the move.
    pub async fn transition_as(
        &self,
        issue_id: Uuid,
        event: IssueEvent,
        actor: Option<Uuid>,
    ) -> Result<Issue> {
        let issue = self.issue(issue_id).await?;
        let from = issue.status_enum();
        let to = hulahoop_core::next(from, &event).map_err(|error| anyhow!(error))?;
        let now = Utc::now().to_rfc3339();

        let status_before = if to == IssueStatus::Blocked {
            Some(from.as_str().to_string())
        } else if from == IssueStatus::Blocked && to != IssueStatus::Blocked {
            None
        } else {
            issue.status_before_blocked.clone()
        };

        sqlx::query(
            "update issues set status = ?, status_before_blocked = ?, updated_at = ? where id = ?",
        )
        .bind(to.as_str())
        .bind(status_before)
        .bind(&now)
        .bind(issue_id)
        .execute(&self.db.pool)
        .await?;

        // A new status means a new round of turns; staying put (`Start`, a
        // self-move) keeps the queue, so the cap counts real turns instead of
        // being reset by every attempt.
        if from != to {
            let _ = self.reset_turns(issue_id, to).await;
            self.record_status_event(issue_id, from, to, actor).await?;
        }
        let issue = self.issue(issue_id).await?;
        self.retire_checkout_when_finished(&issue, from).await;
        // A run that failed or was cancelled leaves the task where it is, for a
        // person to decide: starting the next attempt here retried at once, and a
        // broken host (a full disk) burned a run every second.
        if matches!(event, IssueEvent::CancelRun) && from == to {
            return Ok(issue);
        }
        // Moving a task into a status an agent owns is the dispatch: nobody has
        // to press start, and nothing starts twice because the run table allows
        // one live run per issue.
        if let Err(error) = Box::pin(self.dispatch_if_agent_owns(&issue)).await {
            let _ = self
                .comment(
                    issue_id,
                    hulahoop_core::AuthorType::Server,
                    None,
                    &format!("the workflow wants an agent here, but none could start: {error}"),
                    false,
                )
                .await;
        }
        self.issue(issue_id).await
    }

    /// Who moved a task where: the history a person reads, with the actor's name.
    /// A move the server makes itself has no actor.
    async fn record_status_event(
        &self,
        issue_id: Uuid,
        from: IssueStatus,
        to: IssueStatus,
        actor: Option<Uuid>,
    ) -> Result<()> {
        sqlx::query(
            "insert into issue_events (id, issue_id, kind, from_status, to_status, actor_id, created_at) \
             values (?, ?, 'status', ?, ?, ?, ?)",
        )
        .bind(Uuid::now_v7())
        .bind(issue_id)
        .bind(from.as_str())
        .bind(to.as_str())
        .bind(actor)
        .bind(Utc::now().to_rfc3339())
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// A task that just became Done or Cancelled takes no more turns, so its
    /// checkout goes: a runner job forgets the workspace in the mirror and
    /// deletes the directory, because the runner owns the checkouts. A task
    /// that is reopened before that job ran keeps its checkout. A failure to
    /// queue or drop the job costs disk space and nothing else, so it is
    /// logged, not raised into the move.
    async fn retire_checkout_when_finished(&self, issue: &Issue, from: IssueStatus) {
        let finished = issue.status_enum().is_terminal();
        if from.is_terminal() && !finished {
            if let Err(error) = self.keep_current_checkout(issue).await {
                tracing::warn!(issue = %issue.id, %error, "could not drop the checkout cleanup");
            }
            return;
        }
        if from.is_terminal() || !finished {
            return;
        }
        if let Err(error) = self.queue_cleanup(issue, CLEANUP_FINISHED).await {
            tracing::warn!(issue = %issue.id, %error, "could not queue the checkout cleanup");
        }
    }

    /// The checkout a task with a repository works in, and the project and
    /// repository that place it. A task with no repository works in scratch
    /// directories the runner removes itself.
    async fn task_checkout(
        &self,
        issue: &Issue,
    ) -> Result<Option<(Uuid, Uuid, std::path::PathBuf)>> {
        let Some(repo_id) = issue.repo_id else {
            return Ok(None);
        };
        let project_id = match issue.project_id {
            Some(id) => id,
            None => {
                sqlx::query_scalar::<_, Uuid>("select project_id from repos where id = ?")
                    .bind(repo_id)
                    .fetch_one(&self.db.pool)
                    .await?
            }
        };
        let checkout =
            contract::checkout_dir(&self.db.data_dir, &project_id.to_string(), &issue.id);
        Ok(Some((repo_id, project_id, checkout)))
    }

    /// Queue the job that deletes a task's checkout as `issue` places it.
    /// `reason` is [`CLEANUP_FINISHED`] for a task that takes no more turns, or
    /// [`CLEANUP_MOVED`] for the checkout a task left behind when it changed
    /// project. The runner derives the path from the ids again, so the payload
    /// cannot point it anywhere else.
    pub(crate) async fn queue_cleanup(&self, issue: &Issue, reason: &str) -> Result<Option<Uuid>> {
        let Some((repo_id, project_id, checkout)) = self.task_checkout(issue).await? else {
            return Ok(None);
        };
        let id = self
            .queue_job(
                repo_id,
                Some(issue.id),
                "cleanup",
                serde_json::json!({
                    "checkout": checkout,
                    "project_id": project_id,
                    "issue_id": issue.id,
                    "reason": reason,
                }),
            )
            .await?;
        Ok(Some(id))
    }

    /// Drops any queued cleanup of the checkout the task works in now: the
    /// task was reopened, or moved back to a project it left, and its next
    /// turn needs that checkout.
    pub(crate) async fn keep_current_checkout(&self, issue: &Issue) -> Result<()> {
        let Some((_, _, checkout)) = self.task_checkout(issue).await? else {
            return Ok(());
        };
        sqlx::query(
            "delete from runner_jobs where kind = 'cleanup' and status = 'queued'
               and issue_id = ? and json_extract(payload, '$.checkout') = ?",
        )
        .bind(issue.id)
        .bind(checkout.to_string_lossy().to_string())
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Fill the turn queue for the status a task just entered.
    ///
    /// The document names the team; nothing starts until the queue exists, and the
    /// order in `Users:` *is* the order of turns.
    pub(super) async fn reset_turns(&self, issue_id: Uuid, status: IssueStatus) -> Result<()> {
        let issue = self.issue(issue_id).await?;
        let agents = self.turn_agents(issue.workspace_id, status).await?;
        sqlx::query(
            "update issues set turn_queue = ?, turn_served = '[]', turns_used = 0 where id = ?",
        )
        .bind(serde_json::json!(agents).to_string())
        .bind(issue_id)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Turn the queue so the agent behind `asking_run` is first, keeping the
    /// order of everyone else. An agent the status no longer names changes
    /// nothing: the document's order stands.
    pub(super) async fn asker_takes_the_next_turn(
        &self,
        issue_id: Uuid,
        asking_run: Uuid,
    ) -> Result<()> {
        let asker: Option<(Uuid,)> = sqlx::query_as("select agent_id from runs where id = ?")
            .bind(asking_run)
            .fetch_optional(&self.db.pool)
            .await?;
        let Some((asker,)) = asker else {
            return Ok(());
        };
        let issue = self.issue(issue_id).await?;
        let mut queue: Vec<String> = serde_json::from_str(&issue.turn_queue).unwrap_or_default();
        let mut place = None;
        for (index, name) in queue.iter().enumerate() {
            if self.agent_for_name(issue.workspace_id, Some(name)).await? == Some(asker) {
                place = Some(index);
                break;
            }
        }
        let Some(place) = place.filter(|place| *place > 0) else {
            return Ok(());
        };
        queue.rotate_left(place);
        sqlx::query("update issues set turn_queue = ? where id = ?")
            .bind(serde_json::json!(queue).to_string())
            .bind(issue_id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// The next agent owed a turn in this status, if any.
    ///
    /// The queue holds names because that is what the document says; service is
    /// recorded by id, because an agent's display name can be anything while the
    /// row that ran is unambiguous.
    /// A move a person makes, held to the document: only a status the current one
    /// declares is a move, so a stopped task has the exits its workflow names and
    /// nothing else.
    pub async fn move_declared(&self, issue_id: Uuid, target: IssueStatus) -> Result<Issue> {
        self.move_declared_as(issue_id, target, None).await
    }

    /// [`Self::move_declared`] on behalf of a person, who is recorded on the move.
    pub async fn move_declared_as(
        &self,
        issue_id: Uuid,
        target: IssueStatus,
        actor: Option<Uuid>,
    ) -> Result<Issue> {
        let issue = self.issue(issue_id).await?;
        let moves = self
            .workflow_moves(issue.workspace_id, issue.status_enum())
            .await?;
        if !moves.contains(&target) {
            let allowed = match moves.as_slice() {
                [] => "nothing".to_string(),
                moves => moves
                    .iter()
                    .map(|status| status.title())
                    .collect::<Vec<_>>()
                    .join(", "),
            };
            bail!(
                "the document does not move `{}` to {}. It names {}.",
                issue.status_enum().title(),
                target.title(),
                allowed
            );
        }
        self.move_to_as(issue_id, target, actor).await
    }

    /// The newest head the issue published, whoever published it: the work a
    /// review judged stays the base of the turns that follow it.
    pub(crate) async fn newest_head(&self, issue_id: Uuid) -> Result<Option<String>> {
        Ok(sqlx::query_scalar::<_, String>(
            "select head_bookmark from runs where issue_id = ? and head_bookmark is not null \
             order by created_at desc limit 1",
        )
        .bind(issue_id)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// The run under review: the one a status handed over when there is one,
    /// otherwise the newest finished run that published a head. A second turn in
    /// a status reads the work of the turn before it, which is the point of a team
    /// in a column.
    ///
    /// A task with no repository publishes no heads, so its work is the newest
    /// finished turn other than the one doing the judging (`judging`).
    pub async fn run_under_review(
        &self,
        issue: &crate::model::Issue,
        judging: Option<Uuid>,
    ) -> Result<Uuid> {
        if let Some(id) = issue.current_run_id.filter(|id| Some(*id) != judging) {
            return Ok(id);
        }
        let query = if issue.repo_id.is_some() {
            "select id from runs
              where issue_id = ? and status = 'succeeded'
                and head_bookmark is not null and id is not ?
              order by created_at desc limit 1"
        } else {
            "select id from runs
              where issue_id = ? and status = 'succeeded' and id is not ?
              order by created_at desc limit 1"
        };
        sqlx::query_scalar::<_, Uuid>(query)
            .bind(issue.id)
            .bind(judging)
            .fetch_optional(&self.db.pool)
            .await?
            .ok_or_else(|| anyhow!("there is no finished run on this issue to review yet"))
    }

    pub(crate) async fn next_turn_agent(&self, issue: &Issue) -> Result<Option<String>> {
        let queue: Vec<String> = serde_json::from_str(&issue.turn_queue).unwrap_or_default();
        let served: Vec<String> = serde_json::from_str(&issue.turn_served).unwrap_or_default();
        if queue.is_empty() {
            // A task that predates the queue still gets one turn from the document.
            if served.is_empty() {
                return self
                    .workflow_agent(issue.workspace_id, issue.status_enum())
                    .await;
            }
            return Ok(None);
        }
        for name in queue {
            let id = self
                .agent_for_name(issue.workspace_id, Some(&name))
                .await?
                .map(|id| id.to_string());
            match id {
                Some(id) if served.contains(&id) => continue,
                Some(_) => return Ok(Some(name)),
                // A name nobody answers to cannot take a turn.
                None => continue,
            }
        }
        Ok(None)
    }

    /// Record that an agent has had its turn in the current status.
    pub(super) async fn mark_served(&self, issue: &Issue, agent_id: Uuid) -> Result<()> {
        let mut served: Vec<String> = serde_json::from_str(&issue.turn_served).unwrap_or_default();
        let id = agent_id.to_string();
        if !served.contains(&id) {
            served.push(id);
        }
        sqlx::query("update issues set turn_served = ? where id = ?")
            .bind(serde_json::json!(served).to_string())
            .bind(issue.id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Move a task to a status by name.
    ///
    /// The state machine only knows the shapes it was born with; a workflow is
    /// what decides where a task goes next. Everything a transition does besides
    /// the shape — clearing a block, dispatching whoever owns the new status —
    /// happens here too, because the workflow is the source of truth.
    pub async fn move_to(&self, issue_id: Uuid, target: IssueStatus) -> Result<Issue> {
        self.move_to_as(issue_id, target, None).await
    }

    async fn move_to_as(
        &self,
        issue_id: Uuid,
        target: IssueStatus,
        actor: Option<Uuid>,
    ) -> Result<Issue> {
        let issue_before = self.issue(issue_id).await?;
        if issue_before.status_enum() == target {
            return Ok(issue_before);
        }
        // A task that goes to Blocked remembers where it was, whoever moved it:
        // answering the block is what sends it back there.
        let status_before = (target == IssueStatus::Blocked)
            .then(|| issue_before.status_enum().as_str().to_string());
        sqlx::query(
            "update issues set status = ?, status_before_blocked = ?, updated_at = ? where id = ?",
        )
        .bind(target.as_str())
        .bind(status_before)
        .bind(Utc::now().to_rfc3339())
        .bind(issue_id)
        .execute(&self.db.pool)
        .await?;

        let _ = self.reset_turns(issue_id, target).await;
        self.record_status_event(issue_id, issue_before.status_enum(), target, actor)
            .await?;
        // Back where its repository was chosen, before anything was written
        // there, a task chooses again.
        let issue = self.issue(issue_id).await?;
        if let Err(error) = self.reopen_repository_choice(&issue, target).await {
            tracing::warn!(issue = %issue_id, %error, "could not give the repository choice back");
        }
        let issue = self.issue(issue_id).await?;
        self.retire_checkout_when_finished(&issue, issue_before.status_enum())
            .await;
        // In review is where a person reads the work, and they read it on the
        // pull request, whoever made the move: an agent's handover or a person.
        if target == IssueStatus::InReview {
            if let Err(error) = self.ensure_pull_request(&issue).await {
                let _ = self
                    .comment(
                        issue_id,
                        hulahoop_core::AuthorType::Server,
                        None,
                        &format!("the pull request could not be opened: {error}"),
                        false,
                    )
                    .await;
            }
        }
        if let Err(error) = Box::pin(self.dispatch_if_agent_owns(&issue)).await {
            let _ = self
                .comment(
                    issue_id,
                    hulahoop_core::AuthorType::Server,
                    None,
                    &format!("the workflow wants an agent here, but none could start: {error}"),
                    false,
                )
                .await;
        }
        self.issue(issue_id).await
    }

    /// What a run on this status *is*, for the record: a review, or work.
    ///
    /// It no longer decides who may run — the workflow names the agent. It only
    /// tells the engine which shape of completion to expect, because a review
    /// writes a verdict and work opens a pull request.
    /// Start a run when the workflow says an agent owns this status, and only
    /// while the task can still move: a blocked task waits for a person, and a
    /// finished one is done. A section that names an agent in either place would
    /// otherwise start turns on a task nobody can advance.
    pub(crate) async fn dispatch_if_agent_owns(&self, issue: &Issue) -> Result<()> {
        let status = issue.status_enum();
        if status == IssueStatus::Blocked || status.is_terminal() {
            return Ok(());
        }
        let workspace = issue.workspace_id;
        if self.workflow_owner(workspace, issue.status_enum()).await?
            != hulahoop_core::workflow::Owner::Agent
        {
            return Ok(());
        }
        // One live run per issue, and no second reviewer pass for a head that
        // already has a verdict.
        let live: Option<(Uuid,)> = sqlx::query_as(
            "select id from runs where issue_id = ? and status in ('queued', 'running')",
        )
        .bind(issue.id)
        .fetch_optional(&self.db.pool)
        .await?;
        if live.is_some() {
            return Ok(());
        }
        // Who serves the turn is the workflow's decision, and only that: what the
        // turn turns out to be is read from what it does, not from who did it.
        let named = self.next_turn_agent(issue).await?;
        let agent = self.agent_for_name(workspace, named.as_deref()).await?;
        // A head that already carries a verdict is not judged twice: the agent
        // who judged it has nothing to add until the work changes. Anyone else
        // still takes the turn, so a rework asked for after an approval (a
        // person's "request changes") reaches the agent who does the work.
        // With nobody named, there is no telling who would judge, so any verdict
        // on the head holds the turn as before.
        if let Some(head) = issue.current_run_id {
            let reviewed: Option<(Uuid,)> = sqlx::query_as(
                "select reviews.id from reviews join runs on runs.id = reviews.reviewer_run_id
                  where reviews.reviewed_run_id = ? and (? is null or runs.agent_id = ?) limit 1",
            )
            .bind(head)
            .bind(agent)
            .bind(agent)
            .fetch_optional(&self.db.pool)
            .await?;
            if reviewed.is_some() {
                return Ok(());
            }
        }
        // A status that keeps passing the turn around gets fenced: the cap is in
        // the document (`Turns:`), and hitting it is a question for a person.
        let cap = self.turn_cap(workspace, issue.status_enum()).await?;
        if issue.turns_used >= cap {
            let _ = self
                .comment(
                    issue.id,
                    hulahoop_core::AuthorType::Server,
                    None,
                    &format!(
                        "`{}` has taken {used} turns, which is the limit this workflow sets (`Turns: {cap}`). Somebody has to look at it.",
                        issue.status_enum().title(),
                        used = issue.turns_used
                    ),
                    // Pinned, so the blocked task shows why it stopped instead
                    // of waiting on a question nobody asked.
                    true,
                )
                .await;
            self.move_to(issue.id, IssueStatus::Blocked).await?;
            return Ok(());
        }
        self.notice_rounds(issue, cap).await?;
        // A queue where everybody has served is the workflow's answer, so an
        // automatic turn stays quiet instead of handing the work to whoever
        // happens to be bound to the project.
        let queued: Vec<String> = serde_json::from_str(&issue.turn_queue).unwrap_or_default();
        if !queued.is_empty() && agent.is_none() {
            return Ok(());
        }

        // The parent is the turn this one answers: that is where the message
        // the next agent has to read lives.
        let parent = self.turn_to_answer(issue, agent).await?;
        // The turn is spent with the run that takes it, in one write: a start
        // the server refused (no preflight yet, the run cap) costs the task
        // nothing, and a run that fails at once refunds a turn already spent.
        self.start_run_spending(issue.id, agent, parent, true)
            .await?;
        Ok(())
    }

    /// Say on the task, once, that a status has passed between the same two
    /// agents for the configured rounds. Only counts: whether the findings are
    /// the same is for the agents and the people reading to say.
    async fn notice_rounds(&self, issue: &Issue, cap: i64) -> Result<()> {
        let rounds = self
            .round_cap(issue.workspace_id, issue.status_enum())
            .await?;
        if issue.turns_used != rounds * 2 || issue.turns_used >= cap {
            return Ok(());
        }
        let names: Vec<(String,)> = sqlx::query_as(
            "select agents.name from runs join agents on agents.id = runs.agent_id
              where runs.issue_id = ? and runs.status in ('succeeded', 'failed', 'cancelled', 'timed_out')
              order by runs.created_at desc limit 2",
        )
        .bind(issue.id)
        .fetch_all(&self.db.pool)
        .await?;
        let [(latest,), (before,)] = names.as_slice() else {
            return Ok(());
        };
        if latest == before {
            return Ok(());
        }
        let unit = if rounds == 1 { "round" } else { "rounds" };
        let body = format!(
            "`{}` has passed between {before} and {latest} for {rounds} {unit} (`Rounds: {rounds}`). If the same finding keeps coming back, ask a person with a question instead of repeating it.",
            issue.status_enum().title(),
        );
        // A start that is refused spends no turn, so the next dispatch meets the
        // same count: the notice is posted once per wording, not once per sweep.
        let said: Option<(Uuid,)> = sqlx::query_as(
            "select id from comments where issue_id = ? and author_type = 'server' and body = ? limit 1",
        )
        .bind(issue.id)
        .bind(&body)
        .fetch_optional(&self.db.pool)
        .await?;
        if said.is_some() {
            return Ok(());
        }
        let _ = self
            .comment(
                issue.id,
                hulahoop_core::AuthorType::Server,
                None,
                &body,
                false,
            )
            .await;
        Ok(())
    }

    /// Start the tasks that were waiting for this agent's probe.
    pub async fn retry_owed_turns(&self, repo_id: Uuid, agent_id: Uuid) -> Result<()> {
        let rows: Vec<(Uuid,)> = sqlx::query_as(
            "select id from issues where repo_id = ? and status not in ('backlog', 'blocked', 'done', 'in_review')",
        )
        .bind(repo_id)
        .fetch_all(&self.db.pool)
        .await?;
        for (issue_id,) in rows {
            let issue = match self.issue(issue_id).await {
                Ok(issue) => issue,
                Err(_) => continue,
            };
            // Only a task whose next turn belongs to this agent: a probe passing
            // must not push somebody else's task forward.
            let named = match self.next_turn_agent(&issue).await {
                Ok(named) => named,
                Err(_) => continue,
            };
            let owed = match self
                .agent_for_name(issue.workspace_id, named.as_deref())
                .await
            {
                Ok(owed) => owed,
                Err(_) => continue,
            };
            match owed {
                Some(id) if id == agent_id => {
                    let _ = Box::pin(self.dispatch_if_agent_owns(&issue)).await;
                }
                // `Any agent` means the project's binding, which may be this one.
                None => {
                    let _ = Box::pin(self.dispatch_if_agent_owns(&issue)).await;
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Record a run the server could not finish, mark it failed, and refund its turn.
    pub async fn finish_server_error(
        &self,
        issue_id: Uuid,
        agent_id: Uuid,
        error: &str,
        run_id: Uuid,
    ) -> Result<()> {
        let message = format!("the server could not finish this run: {error}");
        let run = self.run(run_id).await?;
        let usage = self.run_usage(&run, None).await;
        sqlx::query("update runs set status = 'failed', error = ?, finished_at = ? where id = ?")
            .bind(&message)
            .bind(crate::db::now_rfc3339())
            .bind(run_id)
            .execute(&self.db.pool)
            .await?;
        persist_run_metrics(&self.db, &run, &usage, Some(&message)).await?;
        self.publish_diff(run_id);
        self.comment(
            issue_id,
            hulahoop_core::AuthorType::Server,
            None,
            &format!("{message}\n\nThe turn was given back, so this did not cost the task one of its turns."),
            false,
        )
        .await?;
        self.refund_turn(issue_id, agent_id).await;
        Ok(())
    }

    /// Give a turn back.
    ///
    /// A turn is spent when a run is dispatched. If the server then fails while
    /// finishing that run — a rule that does not hold for this workflow, a column
    /// that is null where a value was assumed — the agent never got to act, so
    /// the turn it spent has to return, or a cap of six becomes a cap of five.
    ///
    /// Only the count returns: `turn_served` is a non-null JSON list, and
    /// setting it to null (as this once did) failed the whole update, so no
    /// turn ever came back.
    pub async fn refund_turn(&self, issue_id: Uuid, agent_id: Uuid) {
        if let Err(error) =
            sqlx::query("update issues set turns_used = max(0, turns_used - 1) where id = ?")
                .bind(issue_id)
                .execute(&self.db.pool)
                .await
        {
            tracing::warn!(%issue_id, %agent_id, %error, "could not give a turn back");
        }
    }

    /// Queue a probe for this agent against every repository in its workspace.
    ///
    /// A probe answers "can this command line start in this repo", so it belongs
    /// to the moment a command line changes, not to the moment work arrives: an
    /// agent saved with a working harness should never make a task wait on one.
    pub async fn probe_everywhere(&self, agent_id: Uuid) -> Result<usize> {
        let agent = self.agent(agent_id).await?;
        sqlx::query("delete from agent_preflight where agent_id = ?")
            .bind(agent_id)
            .execute(&self.db.pool)
            .await?;
        let repos: Vec<(Uuid,)> = sqlx::query_as(
            "select r.id from repos r join projects p on p.id = r.project_id where p.workspace_id = ?",
        )
        .bind(agent.workspace_id)
        .fetch_all(&self.db.pool)
        .await?;
        for (repo_id,) in &repos {
            let existing: Option<(Uuid,)> = sqlx::query_as(
                "select id from runner_jobs where repo_id = ? and kind = 'preflight' and status in ('queued', 'running') and json_extract(payload, '$.agent_id') = ?",
            )
            .bind(repo_id)
            .bind(agent_id.to_string())
            .fetch_optional(&self.db.pool)
            .await?;
            if existing.is_none() {
                self.queue_job(
                    *repo_id,
                    None,
                    "preflight",
                    serde_json::json!({
                        "agent_id": agent_id,
                        "adapter": agent.adapter,
                        "model": agent.model,
                    }),
                )
                .await?;
            }
        }
        Ok(repos.len())
    }

    /// The run whose message the next turn has to read.
    ///
    /// While the newest review of the task's head asks for changes, that review
    /// is it, whatever happened since: a rework that was cut short, or a turn
    /// that changed nothing and left the task for a person, did not answer it.
    /// The reviewer's own next turn is the exception, since it wrote it.
    /// Otherwise it is the last turn that was finished, whoever took it.
    async fn turn_to_answer(&self, issue: &Issue, agent: Option<Uuid>) -> Result<Option<Uuid>> {
        if let Some(head) = issue.current_run_id {
            let newest: Option<(String, Option<Uuid>, Option<Uuid>)> = sqlx::query_as(
                "select reviews.verdict, reviews.reviewer_run_id, runs.agent_id
                   from reviews left join runs on runs.id = reviews.reviewer_run_id
                  where reviews.reviewed_run_id = ?
                  order by reviews.created_at desc limit 1",
            )
            .bind(head)
            .fetch_optional(&self.db.pool)
            .await?;
            if let Some((verdict, Some(review), reviewer)) = newest {
                if verdict == "changes_requested" && reviewer != agent {
                    return Ok(Some(review));
                }
            }
        }
        self.last_handover_run(issue.id).await
    }

    /// The newest run on this task that finished its turn and so handed
    /// something over: a message, a review, a head.
    ///
    /// A run that failed, timed out or was cancelled is passed over. It was cut
    /// short, by the host or by a person, and has nothing for the next agent to
    /// read; the turn it was answering is still the one to answer.
    pub async fn last_handover_run(&self, issue_id: Uuid) -> Result<Option<Uuid>> {
        let row: Option<(Uuid,)> = sqlx::query_as(
            "select id from runs where issue_id = ? and status = 'succeeded' order by created_at desc limit 1",
        )
        .bind(issue_id)
        .fetch_optional(&self.db.pool)
        .await?;
        Ok(row.map(|(id,)| id))
    }

    /// Resolve the workflow's `Agent:` value to a concrete agent: a name in the
    /// workspace wins, `any` and an empty value fall back to the project binding.
    pub(crate) async fn agent_for_name(
        &self,
        workspace_id: Uuid,
        name: Option<&str>,
    ) -> Result<Option<Uuid>> {
        if let Some(name) = name.map(|name| name.trim().trim_start_matches('@')) {
            if !name.eq_ignore_ascii_case("any") {
                // `@TestAuthor`, `test author` and `TestAuthor` are the same
                // person; spaces and the `@` are how people write, not identity.
                let found: Option<(Uuid,)> = sqlx::query_as(
                    "select id from agents where workspace_id = ? and lower(replace(name, ' ', '')) = lower(replace(?, ' ', '')) limit 1",
                )
                .bind(workspace_id)
                .bind(name)
                .fetch_optional(&self.db.pool)
                .await?;
                if let Some((id,)) = found {
                    return Ok(Some(id));
                }
            }
        }
        Ok(None)
    }

    pub async fn comment(
        &self,
        issue_id: Uuid,
        author: hulahoop_core::AuthorType,
        author_id: Option<&str>,
        body: &str,
        pinned: bool,
    ) -> Result<Uuid> {
        self.comment_on_run(issue_id, author, author_id, body, pinned, None)
            .await
    }

    /// A comment that came out of a run: the run's summary, its question, a
    /// reviewer's rejection, the pull request it opened. Linking the run lets a
    /// reader jump from what was said to the transcript that said it.
    pub async fn comment_on_run(
        &self,
        issue_id: Uuid,
        author: hulahoop_core::AuthorType,
        author_id: Option<&str>,
        body: &str,
        pinned: bool,
        run_id: Option<Uuid>,
    ) -> Result<Uuid> {
        let id = Uuid::now_v7();
        sqlx::query("insert into comments (id, issue_id, author_type, author_id, body, pinned, run_id, created_at) values (?, ?, ?, ?, ?, ?, ?, ?)")
            .bind(id)
            .bind(issue_id)
            .bind(author.as_str())
            .bind(author_id)
            .bind(body)
            .bind(pinned)
            .bind(run_id)
            .bind(crate::db::now_rfc3339())
            .execute(&self.db.pool)
            .await?;
        if pinned {
            sqlx::query("update issues set pinned_comment_id = ? where id = ?")
                .bind(id)
                .bind(issue_id)
                .execute(&self.db.pool)
                .await?;
        }
        Ok(id)
    }

    /// A person sends the work back: what they asked for becomes a comment the
    /// Developer reads, and the task returns to In progress so it is reworked.
    /// The same path serves the task screen and a pull request review.
    pub async fn request_changes(&self, issue_id: Uuid, body: &str) -> Result<Issue> {
        self.request_changes_as(issue_id, body, None).await
    }

    /// [`Self::request_changes`] on behalf of a person, who is named on the
    /// comment and recorded on the move.
    pub async fn request_changes_as(
        &self,
        issue_id: Uuid,
        body: &str,
        actor: Option<Uuid>,
    ) -> Result<Issue> {
        self.comment(
            issue_id,
            hulahoop_core::AuthorType::Human,
            actor.map(|id| id.to_string()).as_deref(),
            body,
            false,
        )
        .await?;
        self.transition_as(issue_id, IssueEvent::RequestChanges, actor)
            .await
    }
}

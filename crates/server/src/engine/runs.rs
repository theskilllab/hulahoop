//! Starting, cancelling and reading runs.

use super::*;

impl Engine {
    pub(crate) async fn live_run_on_issue(&self, issue_id: Uuid) -> Result<Option<Run>> {
        Ok(sqlx::query_as::<_, Run>(
            "select * from runs where issue_id = ? and status in ('queued','running') limit 1",
        )
        .bind(issue_id)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// Any agent in this workspace: the one whose last run is oldest, so a status
    /// that says `any` gets a rotation through the roster instead of one
    /// favourite. The workflow names people by name; this is what `any` means
    /// when there is no name to look up.
    pub async fn any_agent(&self, workspace_id: Uuid) -> Result<Option<Uuid>> {
        let row: Option<(Uuid,)> = sqlx::query_as(
            "select a.id from agents a
               left join (select agent_id, max(created_at) as ran_at from runs group by agent_id) r
                 on r.agent_id = a.id
              where a.workspace_id = ?
              order by coalesce(r.ran_at, '') asc, a.name asc
              limit 1",
        )
        .bind(workspace_id)
        .fetch_optional(&self.db.pool)
        .await?;
        Ok(row.map(|(agent_id,)| agent_id))
    }

    pub async fn start_run(
        &self,
        issue_id: Uuid,
        agent_id: Option<Uuid>,
        parent_run_id: Option<Uuid>,
    ) -> Result<Run> {
        self.start_run_spending(issue_id, agent_id, parent_run_id, false)
            .await
    }

    /// [`Engine::start_run`], spending one of the task's turns with the run
    /// when `spend_turn` is set.
    #[expect(
        clippy::too_many_lines,
        reason = "longer than the limit when it was set; split it"
    )]
    pub(super) async fn start_run_spending(
        &self,
        issue_id: Uuid,
        agent_id: Option<Uuid>,
        parent_run_id: Option<Uuid>,
        spend_turn: bool,
    ) -> Result<Run> {
        let issue = self.issue(issue_id).await?;
        // A task with no repository still runs: the agent works in an empty
        // scratch directory, and its output is what it says and attaches.
        let repo: Option<Repo> = match issue.repo_id {
            Some(repo_id) => Some(
                sqlx::query_as("select * from repos where id = ?")
                    .bind(repo_id)
                    .fetch_one(&self.db.pool)
                    .await?,
            ),
            None => None,
        };

        // The workflow decides who works a status. When it names an agent, that
        // agent runs; `any` means whichever agent in the workspace has waited
        // longest. A status that names nobody starts nothing.
        let named = self.next_turn_agent(&issue).await?;
        let by_name = self
            .agent_for_name(issue.workspace_id, named.as_deref())
            .await?;
        let by_name = match (by_name, named.as_deref()) {
            (None, Some(name)) if name.eq_ignore_ascii_case("any") => {
                self.any_agent(issue.workspace_id).await?
            }
            (found, _) => found,
        };
        let agent_id = match (agent_id, by_name) {
            (Some(id), _) => id,
            (None, Some(id)) => id,
            // Nobody to run. Which of the two reasons it is decides what the
            // person reading the task has to do about it.
            (None, None) => {
                let queued: Vec<String> =
                    serde_json::from_str(&issue.turn_queue).unwrap_or_default();
                if !queued.is_empty() {
                    bail!(
                        "every agent the workflow names for {} has taken a turn there, so nothing starts until a person moves the task.",
                        issue.status_enum().title()
                    );
                }
                match named.as_deref() {
                    Some(name) => bail!(
                        "the workflow names {name} for {}, and no agent in this workspace answers to that name. Rename the agent, or name the agent the document means.",
                        issue.status_enum().title()
                    ),
                    None => bail!(
                        "the workflow names nobody for {}, so nothing starts. Give the status a `Users:` line naming an agent or `human`.",
                        issue.status_enum().title()
                    ),
                }
            }
        };

        // A probe is the only evidence about the CLI, so a run without one would
        // be a bet on an unknown binary. Probes run inside a checkout, so a
        // repo-less task has nothing to probe against and skips the gate.
        let preflight: Option<(i64, Option<String>)> = match issue.repo_id {
            Some(repo_id) => {
                sqlx::query_as(
                    "select ok, detail from agent_preflight where agent_id = ? and repo_id = ?",
                )
                .bind(agent_id)
                .bind(repo_id)
                .fetch_optional(&self.db.pool)
                .await?
            }
            None => Some((1, None)),
        };
        match (preflight, issue.repo_id) {
            (None, Some(repo_id)) => {
                let agent = self.agent(agent_id).await?;
                self.queue_job(
                    repo_id,
                    Some(issue_id),
                    "preflight",
                    serde_json::json!({
                        "agent_id": agent_id,
                        "adapter": agent.adapter,
                        "model": agent.model,
                    }),
                )
                .await?;
                bail!(
                    "agent {agent_id} has not passed preflight on this repo yet. A probe was queued; retry when Settings shows it green."
                );
            }
            (Some((0, detail)), _) => bail!(
                "agent {agent_id} failed its preflight: {}. Fix the adapter setup in Settings, then re-run the probe.",
                detail.unwrap_or_default()
            ),
            _ => {}
        }

        if let Some(live) = self.live_run_on_issue(issue_id).await? {
            bail!("a run is already active on this issue ({})", live.id);
        }
        // Runs on one repository no longer wait for each other here: each task
        // has its own checkout, the runner takes turns on the shared mirror, and
        // the run is queued until the host has room for it (`claim_run`).

        // The cap counts runs since the last human override, so clearing it is a
        // deliberate act rather than a side effect of a new attempt.
        let count = self.runs_since_cap(&issue).await?;
        if count >= hulahoop_core::RUNS_PER_ISSUE {
            let excluded = cap_excluded_note(self.runs_excluded_from_cap(&issue).await?);
            bail!(
                "this issue has used {count} of {} runs. {excluded}Human override required: call clearRunCap to continue.",
                hulahoop_core::RUNS_PER_ISSUE
            );
        }

        // The model is frozen onto the run: a roster edit later must not rewrite
        // what a past run cost.
        let run_agent = self.agent(agent_id).await?;

        // A turn starts where the turn before it ended. The parent is the run the
        // workflow handed over from, so its head is the base; with no parent the
        // repository's own base bookmark is. A turn that reads and changes nothing
        // publishes nothing, so the next turn in line still starts from the last
        // head that carried a change. A repo-less run has no bookmarks at all.
        let repo_base = repo
            .as_ref()
            .map(|repo| repo.base_bookmark.clone())
            .unwrap_or_default();
        let base_bookmark = match parent_run_id {
            Some(parent_id) => {
                let parent: Run = sqlx::query_as("select * from runs where id = ?")
                    .bind(parent_id)
                    .fetch_optional(&self.db.pool)
                    .await?
                    .ok_or_else(|| anyhow!("parent run {parent_id} not found"))?;
                match parent.head_bookmark.clone() {
                    Some(head) => head,
                    // A review publishes nothing, and neither does a turn that only
                    // asked. The work still sits on the newest head the issue has, so
                    // a later turn starts there instead of on the repository's base.
                    None => self
                        .newest_head(issue_id)
                        .await?
                        .unwrap_or_else(|| repo_base.clone()),
                }
            }
            None => repo_base.clone(),
        };
        let attempt = issue.attempt + 1;

        let run_id = Uuid::now_v7();
        let artifact_dir = contract::run_artifact_dir(&self.db.data_dir, &run_id);
        std::fs::create_dir_all(&artifact_dir)?;
        // The revision names what the agent was told: the binary's version and the
        // instructions it carried. A roster edit that rewrites them changes it.
        let prompt_revision = format!(
            "{}+{}",
            env!("CARGO_PKG_VERSION"),
            sha256_hex(run_agent.agents_md.as_bytes())
        );

        let price = crate::models::price_per_token(&run_agent.model);
        let mut write = self.db.pool.begin().await?;
        sqlx::query(
            "insert into runs (id, issue_id, repo_id, agent_id, model, adapter_snapshot, connector_id,
                chosen_connector, price_in_per_million, price_out_per_million, attempt, base_bookmark,
                base_revision, prompt_revision, artifact_dir, parent_run_id, status, created_at)
             values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'queued', ?)",
        )
        .bind(run_id)
        .bind(issue_id)
        .bind(issue.repo_id)
        .bind(agent_id)
        .bind(&run_agent.model)
        .bind(&run_agent.adapter)
        .bind(&run_agent.connector)
        .bind(&run_agent.connector)
        .bind(price.map(|(input, _)| input * 1_000_000.0))
        .bind(price.map(|(_, output)| output * 1_000_000.0))
        .bind(attempt)
        .bind(&base_bookmark)
        // The base is a revision expression, not a frozen hash: a turn starts on the
        // bookmark its predecessor published, and resolving it here would mean a
        // second process to ask jj. Storing the bookmark keeps the run on the head
        // that was reviewed, even after another attempt moves it. A repo-less run
        // has no revision to start from.
        .bind(repo.as_ref().map(|_| &base_bookmark))
        .bind(&prompt_revision)
        .bind(artifact_dir.display().to_string())
        // The parent is how the next turn reads the one before it (a review's
        // findings, a handover); dropping it left reworks without the review.
        .bind(parent_run_id)
        .bind(crate::db::now_rfc3339())
        .execute(&mut *write)
        .await?;

        // The agent that picks a task up assigns itself, so the board shows who
        // has it. This is a label for people: dispatch reads WORKFLOWS.md, never
        // the assignee, and a person may reassign at any time. The turn the run
        // takes is spent in the same write as the run itself, so a refund for
        // a run that fails at once always finds it spent.
        sqlx::query(
            "update issues set run_count = run_count + 1, attempt = ?, assignee_type = 'agent', assignee_id = ?, updated_at = ?, turns_used = turns_used + ? where id = ?",
        )
        .bind(issue.attempt + 1)
        .bind(agent_id.to_string())
        .bind(crate::db::now_rfc3339())
        .bind(i64::from(spend_turn))
        .bind(issue_id)
        .execute(&mut *write)
        .await?;
        write.commit().await?;

        // Starting a run never moves the task. An agent works *in* the status it
        // was dispatched for — `To do` stays `To do` while the Architect plans —
        // and the move happens when the run finishes and the workflow hands over.
        // The old pipeline advanced on Start; with turns that would skip the rest
        // of a status's team.
        self.run(run_id).await
    }

    pub async fn agent(&self, id: Uuid) -> Result<crate::model::Agent> {
        sqlx::query_as::<_, crate::model::Agent>("select * from agents where id = ?")
            .bind(id)
            .fetch_optional(&self.db.pool)
            .await?
            .ok_or_else(|| anyhow!("agent {id} not found"))
    }

    pub async fn run(&self, id: Uuid) -> Result<Run> {
        sqlx::query_as::<_, Run>("select * from runs where id = ?")
            .bind(id)
            .fetch_optional(&self.db.pool)
            .await?
            .ok_or_else(|| anyhow!("run {id} not found"))
    }

    pub async fn cancel_run(&self, run_id: Uuid) -> Result<Run> {
        let run = self.run(run_id).await?;
        if !run.status_enum().is_live() {
            bail!("run {run_id} is already {}", run.status_enum());
        }
        if let Some(pgid) = run.pgid {
            kill_process_group(pgid as i32);
        }
        // The stream the run already wrote is the only record of what it spent. A
        // cancelled run reports it instead of reading as a run that spent nothing.
        let usage = self.run_usage(&run, None).await;
        let (tokens_in, tokens_out) = (usage.input_total(), usage.output);
        sqlx::query("update runs set status = 'cancelled', finished_at = ?, error = 'cancelled by a human', tokens_in = ?, tokens_out = ? where id = ?")
            .bind(crate::db::now_rfc3339())
            .bind(tokens_in)
            .bind(tokens_out)
            .bind(run_id)
            .execute(&self.db.pool)
            .await?;
        persist_run_metrics(&self.db, &run, &usage, Some("cancelled by a human")).await?;
        self.publish_diff(run_id);
        // Cancelling a run leaves the issue where it was: a misclick costs one
        // run, never the issue.
        self.transition(run.issue_id, IssueEvent::CancelRun)
            .await
            .ok();
        self.run(run_id).await
    }
}

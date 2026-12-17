//! One turn of an agent: preparing the checkout, running the harness, streaming
//! what it says, and the reminder when a turn owes a tool call.

use super::commands::{InTree, Recorded};
use super::login_sync::LoginSync;
use super::*;
use crate::environment::{self, Machine};
use crate::live;
use crate::live::LiveDiffSource;
use hulahoop_core::{credential, diff};
use std::fs;
use std::fs::OpenOptions;
use std::io::BufWriter;
use std::sync::{Arc, Mutex};
use std::thread;
use tokio::task::JoinHandle;
use tokio::{task, time};

pub(super) use first_words::FirstWords;

mod again;
mod ending;
mod first_words;
mod prepared;
mod room;
mod setup;
mod start;
#[cfg(test)]
mod tests;

use ending::harness_ending;
use prepared::{has_references, Prepared, Step};
use room::{out_of_time, room_wait_message, RoomClock};
use setup::SetupTurn;

/// The turn's plan: `plan.md` in the artifact directory, when it is there, not
/// blank and not oversized.
pub(super) fn read_plan(artifact_dir: &Path) -> Option<String> {
    let path = artifact_dir.join("plan.md");
    if fs::metadata(&path).ok()?.len() > hulahoop_core::COMPLETION_PLAN_LIMIT as u64 {
        return None;
    }
    let text = fs::read_to_string(path).ok()?;
    (!text.trim().is_empty()).then_some(text)
}

/// What a reminder pass needs to start the harness again, in the same
/// session and the same place as the first pass.
pub(super) struct ReminderPass<'a> {
    adapter: Adapter,
    model: &'a str,
    prompt_file: &'a Path,
    tools: &'a RunTools,
    /// Where the tools answer, and the run's token for them.
    mcp_url: &'a str,
    mcp_token: &'a str,
    home: &'a Path,
    /// The first pass's invocation, whose program is already resolved.
    first: &'a adapter::Invocation,
    workdir: &'a Path,
    artifact_dir: &'a Path,
    system_prompt: &'a str,
    env: &'a [(String, String)],
    redactor: &'a Redactor,
    confine: Option<&'a Confinement>,
    wall_clock_minutes: i64,
    /// When the first pass started, so the reminder stays inside the turn's
    /// wall clock.
    started: Instant,
    /// Whether the turn changed files, so it owes a commit title.
    changed: bool,
    /// What the live diff of a second try reads, when git can read the checkout.
    live_diff: Option<LiveDiffSource>,
    /// The watcher of the home's sign-in, when the run holds one that refreshes.
    login_sync: Option<&'a LoginSync>,
}

/// Whether a turn ended cleanly enough to be asked for a call it owed.
pub(super) fn may_remind(outcome: &Outcome, watch: &RunWatch) -> bool {
    outcome.exit_code == Some(0)
        && !outcome.timed_out
        && outcome.error.is_none()
        && !watch.is_stopped()
}

impl Executor {
    pub(super) async fn run_run(&self, mut envelope: Value, watch: Arc<RunWatch>) -> Result<()> {
        // The agent reaches MCP at the address this runner reaches the server.
        envelope["spec"]["mcp_url"] = json!(self.client.mcp_url());
        let run = &envelope["run"];
        let spec = &envelope["spec"];
        let run_id = run["id"].as_str().context("run has no id")?.to_string();
        // The agent heartbeats while it works. Before it starts the run still
        // has to look alive: it may be fetching, waiting its turn at a mirror
        // another run is changing, or in the setup command, and the server reaps a
        // run that stays silent for half a minute. The reply says when the
        // server has stopped the run, cancelled or declared dead, and then
        // whatever works for it is killed.
        // However the run ends, nothing of it is left in its control group.
        let _group = CloseGroupOnDrop(watch.meter.clone());
        let keepalive = AbortOnDrop(self.keepalive(&run_id, watch.clone()));
        if spec["first_words"].as_bool() == Some(true) {
            watch.first_words.expect();
        }
        let result = self.execute_run(&run_id, spec, &watch).await;
        drop(keepalive);
        watch.meter.stopped();
        // A repo-less run's scratch directory is private to the run and goes the
        // moment it is over, whatever the outcome; its artifacts stay under
        // runs/<id>/ like any other run's. So does its harness home.
        if is_repo_less(spec) {
            remove_scratch(&self.data_dir, &run_id);
        }
        remove_run_home(&self.data_dir, &run_id);
        if watch.is_stopped() {
            tracing::info!(run_id, "the server stopped the run, so the runner did too");
            return Ok(());
        }
        if let Err(error) = &result {
            tracing::error!(%error, run_id, "run failed to execute");
            let reason = format!("the runner could not execute the run: {error}");
            if let Err(error) = self
                .post_completion(
                    &run_id,
                    watch
                        .meter
                        .attach(ended_before_agent(StopKind::RunnerError, &reason)),
                )
                .await
            {
                tracing::error!(%error, run_id, "the run's last report was not taken");
            }
        }
        result.map(|_| ())
    }

    /// Heartbeats for the run while it lives, stops it once the server says
    /// it is over, and now and then walks its checkout for the room it took.
    pub(super) fn keepalive(&self, run_id: &str, watch: Arc<RunWatch>) -> JoinHandle<()> {
        let (client, run_id) = (self.client.clone(), run_id.to_string());
        tokio::spawn(async move {
            let mut every = time::interval(Duration::from_secs(
                hulahoop_core::HEARTBEAT_INTERVAL_SECS as u64,
            ));
            let mut beats = 0u64;
            loop {
                every.tick().await;
                if let Ok(beat) = client.heartbeat(&run_id, None, None).await {
                    watch.heard(&run_id, &beat);
                }
                beats += 1;
                if beats.is_multiple_of(DISK_SAMPLE_EVERY) {
                    let meter = watch.meter.clone();
                    let _ = task::spawn_blocking(move || meter.sample_disk()).await;
                }
            }
        })
    }

    /// A run on a task with no repository: an empty scratch directory, the
    /// agent, and its closing message. No repository, lock, clone, workspace,
    /// setup, checks, diff, commit or push — there is nothing to change but the
    /// answer.
    #[expect(
        clippy::too_many_lines,
        reason = "longer than the limit when it was set; split it"
    )]
    pub(super) async fn execute_scratch_run(
        &self,
        run_id: &str,
        spec: &Value,
        watch: &RunWatch,
    ) -> Result<()> {
        let mut prepared = Prepared::start();
        let meter = &watch.meter;
        let adapter = Adapter::parse(spec["adapter"].as_str().unwrap_or_default())
            .ok_or_else(|| anyhow!("unknown adapter in spec"))?;
        let scratch = prepare_scratch(&self.data_dir, run_id)?;
        // The scratch directory starts empty, so all of it is the run's.
        meter.watch_disk(&scratch, 0);
        let artifact_dir = PathBuf::from(spec["artifact_dir"].as_str().unwrap_or_default());
        fs::create_dir_all(&artifact_dir)?;
        let model = spec["model"].as_str().unwrap_or_default().to_string();
        let system_prompt = spec["prompt"].as_str().unwrap_or_default().to_string();
        let input_path = PathBuf::from(spec["input_path"].as_str().unwrap_or_default());
        let wall_clock = spec["timeout_minutes"]
            .as_i64()
            .unwrap_or(hulahoop_core::AGENT_WALL_CLOCK_MINUTES);

        self.client
            .event(
                run_id,
                "checkout",
                json!({ "path": scratch, "scratch": true }),
            )
            .await
            .ok();

        self.prepare_references(run_id, spec).await;
        if has_references(spec) {
            prepared.lap(Step::References);
        }
        // The run has a home of its own, gone with the run; its login files
        // go however this function ends, after the hand-back has read them.
        let home = run_home(&self.data_dir, run_id)?;
        // With no repository there is nothing to set up or format, and the
        // tools are the host's.
        let tree_env = environment::host();
        let confine = confinement(
            spec,
            &TurnPaths {
                workdir: &scratch,
                home: &home,
                artifact_dir: &artifact_dir,
                mirror: None,
                cache: None,
            },
            &self.data_dir,
            tree_env,
            &Recorded::default(),
        )?;
        prepared.lap(Step::Environment);
        let login = LoginFiles::new(spec, &home);
        let env = agent_env(
            spec,
            &scratch,
            &self.data_dir,
            &home,
            confine.as_ref(),
            tree_env,
        )?;
        let host_login = HostLogin::take(
            spec,
            &home,
            &login_cache(spec, &self.data_dir),
            host_home().as_deref(),
        );
        let run_tools = match self.prepare_tools(spec, adapter, &home).await? {
            Ok(run_tools) => run_tools,
            Err(error) => return self.stop_without_tools(run_id, watch, &error).await,
        };
        let redactor = Redactor::new(spec, &env);
        // Stopped before the hand-back, so it never writes a login file back
        // after the hand-back read it or `LoginFiles` removed it.
        let login_sync = LoginSync::spawn(
            self.client.clone(),
            format!("runs/{run_id}"),
            spec,
            &home,
            redactor.clone(),
        );
        self.write_skills(spec, &scratch)?;
        write_memories(spec, &scratch)?;
        let agent_name = spec["agent_name"].as_str().unwrap_or_default();
        let message = adapter::scratch_message_for(agent_name, &input_path, &scratch);
        let prompt_file = adapter::write_system_prompt(&artifact_dir, &system_prompt)?;
        let session = adapter::Session {
            id: run_id,
            home: &home,
            pass: adapter::Pass::First,
        };
        let invocation = adapter::invocation(
            adapter,
            &model,
            &prompt_file,
            &message,
            run_tools.as_ref(),
            run_tools.as_ref().map(|_| &session),
        )?;
        let (invocation, confine) = confine_invocation(invocation, confine)?;
        prepared.lap(Step::Home);
        self.say_prepared(run_id, &prepared).await;
        let started = Instant::now();
        let mut outcome = self
            .spawn_and_stream(
                run_id,
                &scratch,
                &artifact_dir,
                &invocation,
                &system_prompt,
                &message,
                &env,
                wall_clock,
                None,
                &redactor,
                watch,
                confine.as_ref(),
            )
            .await;
        // The reminder pass needs the login files, so it comes before they go.
        if let (Ok(outcome), Some(tools)) = (outcome.as_mut(), run_tools.as_ref()) {
            let pass = ReminderPass {
                adapter,
                model: &model,
                prompt_file: &prompt_file,
                tools,
                mcp_url: spec["mcp_url"].as_str().unwrap_or_default(),
                mcp_token: spec["mcp_token"].as_str().unwrap_or_default(),
                home: &home,
                first: &invocation,
                workdir: &scratch,
                artifact_dir: &artifact_dir,
                system_prompt: &system_prompt,
                env: &env,
                redactor: &redactor,
                confine: confine.as_ref(),
                wall_clock_minutes: wall_clock,
                started,
                changed: false,
                live_diff: None,
                login_sync: login_sync.as_ref(),
            };
            self.try_again_if_cut_off(run_id, watch, outcome, &pass)
                .await;
            self.remind_if_owed(run_id, watch, outcome, pass).await;
        }
        if let Some(login_sync) = login_sync {
            login_sync.stop().await;
        }
        self.hand_back(&format!("runs/{run_id}"), spec, &home).await;
        if let Some(host_login) = &host_login {
            host_login.keep(&home);
        }
        drop(login);
        let outcome = outcome?;
        watch.go_on()?;
        meter.disk_after(dir_size(&scratch));

        let artifact_limit_hit = dir_size(&artifact_dir) > hulahoop_core::ARTIFACT_LIMIT_BYTES;
        self.post_completion(
            run_id,
            meter.attach(json!({
                "status": run_status(&outcome),
                "exit_code": outcome.exit_code,
                "error": outcome.error,
                "stop_kind": outcome.stop.map(StopKind::as_str),
                "diff": "",
                "changed_paths": Vec::<String>::new(),
                "commit": Value::Null,
                "body": outcome.final_text,
                "reminded": outcome.reminded,
                "tried_again": outcome.tried_again,
                "session_expired": outcome.session_expired,
                "plan": read_plan(&artifact_dir),
                "artifact_limit_hit": artifact_limit_hit,
                "transcript": transcript_tail(&outcome),
                "sandbox": sandbox_report(confine.as_ref()),
            })),
        )
        .await?;
        Ok(())
    }

    pub(super) async fn execute_run(
        &self,
        run_id: &str,
        spec: &Value,
        watch: &RunWatch,
    ) -> Result<()> {
        if is_repo_less(spec) {
            return self.execute_scratch_run(run_id, spec, watch).await;
        }
        let mut prepared = Prepared::start();
        let repo_path = host_repository(spec).await?;
        prepared.lap(Step::Fetch);
        self.prepare_references(run_id, spec).await;
        if has_references(spec) {
            prepared.lap(Step::References);
        }
        let checkout = owned_checkout(
            &self.data_dir,
            &spec["checkout_project_id"],
            &spec["issue_id"],
        )?;
        // One run at a time in a task's checkout. The server allows one live
        // run per task, but a run it has a moment ago cancelled or declared dead may
        // still be finishing here, and a cleanup must not delete the checkout
        // under a run; both wait for this.
        let checkout_lock = checkout_lock(&checkout);
        let _in_checkout = checkout_lock.lock().await;
        // The checkout is a workspace of the mirror, so the mirror stays while
        // the run lasts: forgetting it waits.
        let mirror_use = mirror_use(&repo_path);
        let _using_mirror = mirror_use.read().await;
        watch.go_on()?;
        let mut scaffold = None;
        let result = self
            .turn_in_checkout(
                run_id,
                spec,
                watch,
                &repo_path,
                &checkout,
                &mut scaffold,
                &mut prepared,
            )
            .await;
        // A turn that failed on the way still leaves its scaffolding merge
        // behind; it goes before the run is reported failed.
        if let Some(merge) = scaffold.take() {
            let lock = mirror_lock(&repo_path);
            let _turn = lock.lock().await;
            if let Ok(mirror) = Vcs::detect(&repo_path) {
                let _ = mirror.abandon(&merge);
            }
        }
        result
    }

    /// One turn in the task's checkout, with the checkout to itself. The
    /// carried turn's scaffolding merge is left in `scaffold` until it is
    /// abandoned, so the caller abandons it on a path out that did not.
    #[expect(
        clippy::too_many_lines,
        reason = "longer than the limit when it was set; split it"
    )]
    #[expect(
        clippy::too_many_arguments,
        reason = "the timer runs across execute_run and this turn; it is not part of RunWatch"
    )]
    pub(super) async fn turn_in_checkout(
        &self,
        run_id: &str,
        spec: &Value,
        watch: &RunWatch,
        repo_path: &Path,
        checkout: &Path,
        scaffold: &mut Option<String>,
        prepared: &mut Prepared,
    ) -> Result<()> {
        let meter = &watch.meter;
        let (repo_path, checkout) = (repo_path.to_path_buf(), checkout.to_path_buf());
        let adapter = Adapter::parse(spec["adapter"].as_str().unwrap_or_default())
            .ok_or_else(|| anyhow!("unknown adapter in spec"))?;
        let artifact_dir = PathBuf::from(spec["artifact_dir"].as_str().unwrap_or_default());
        fs::create_dir_all(&artifact_dir)?;
        let base_bookmark = spec["base_bookmark"].as_str().unwrap_or("main").to_string();
        // The server resolved the bookmark when it accepted the run. Using the name
        // again here would branch from wherever the bookmark has since moved, and the
        // diff would then blame the agent for commits it never wrote.
        let base_revision = spec["base_revision"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let mut base = if base_revision.is_empty() {
            base_bookmark.clone()
        } else {
            base_revision
        };
        let issue_id = spec["issue_id"].as_str().unwrap_or_default().to_string();
        let attempt = spec["attempt"].as_i64().unwrap_or(0);
        let model = spec["model"].as_str().unwrap_or_default().to_string();
        let system_prompt = spec["prompt"].as_str().unwrap_or_default().to_string();
        let input_path = PathBuf::from(spec["input_path"].as_str().unwrap_or_default());
        let wall_clock = spec["timeout_minutes"]
            .as_i64()
            .unwrap_or(hulahoop_core::AGENT_WALL_CLOCK_MINUTES);

        // What the checkout held before this turn; a task's first turn makes
        // the checkout, so all of it counts as the run's.
        let before = if checkout.exists() {
            dir_size(&checkout)
        } else {
            0
        };
        meter.watch_disk(&checkout, before);

        // Other tasks' runs share the mirror, and every jj command writes its
        // operation log, so changes to it take turns. The agent's own turn runs
        // without the lock; it only works in this task's checkout.
        let mirror_turn = mirror_lock(&repo_path);
        let turn = mirror_turn.lock().await;
        // The task's checkout is a workspace of the mirror, reused across its
        // turns; the checkout lock keeps every other turn out of it.
        // Everything after this point asks the checkout.
        let mirror = Vcs::detect(&repo_path)?;
        mirror.ensure_vcs()?;
        exclude_own(&mirror)?;
        // A task that was in flight when its repository moved to a fresh mirror
        // can name a revision the mirror never had; its bookmark on the remote,
        // or the repository's base there, is where it picks up instead.
        let repo_base = spec["repo_base_bookmark"].as_str().unwrap_or_default();
        let start = mirror.resolve_first(&[
            base.clone(),
            base_bookmark.clone(),
            on_origin(&base_bookmark),
            on_origin(repo_base),
            repo_base.to_string(),
        ])?;
        if mirror.resolve(&base).ok().as_deref() != Some(start.as_str()) {
            tracing::warn!(run_id, %base, %start, "the start revision is not in the mirror; starting from its bookmark instead");
        }
        let start = start::of_turn(&mirror, spec, start);
        base = start.revision.clone();
        mirror.add_workspace(&checkout, &base)?;
        let vcs = Vcs::detect(&checkout)?;

        // A rework starts on the previous head; the task lands on the repository's
        // base. Moving the work onto the newest base before the turn keeps the pull
        // request mergeable and leaves conflicts to the agent that understands them.
        let carried = match spec["repo_base_bookmark"].as_str().filter(|b| !b.is_empty()) {
            Some(landing) => match vcs.newest_base(landing) {
                Some(newest) => vcs.carry_onto(&checkout, &base, &newest).unwrap_or_else(|error| {
                    tracing::warn!(%error, run_id, "could not move the work onto the newest base");
                    None
                }),
                None => None,
            },
            None => None,
        };
        // The scaffolding merge goes before the run is reported, however it
        // ends: the server starts the task's next turn the moment it hears.
        // What a failed attempt at this turn left is brought over after the
        // carry, so it lands on the newest base like the rest of the work.
        let resumed = match spec["unfinished_revision"]
            .as_str()
            .filter(|revision| !revision.is_empty())
        {
            Some(revision) => vcs
                .take_unfinished(&checkout, revision)
                .unwrap_or_else(|error| {
                    tracing::warn!(%error, run_id, "could not bring over the failed attempt's changes; starting without them");
                    false
                }),
            None => false,
        };
        let tracked = tracked_own(&vcs, &checkout);
        *scaffold = carried.as_ref().and_then(|c| c.merge.clone());
        drop(turn);
        if start.from_pull_request {
            self.client
                .event(run_id, "stderr", json!({ "line": start::UPDATED_NOTE }))
                .await
                .ok();
        }
        if !tracked.is_empty() {
            self.client
                .event(
                    run_id,
                    "stderr",
                    json!({ "line": tracked_note(tracked.len()) }),
                )
                .await
                .ok();
        }
        if let Some(carried) = &carried {
            base = carried.diff_base.clone();
            self.client
                .event(
                    run_id,
                    "rebase",
                    json!({ "onto": spec["repo_base_bookmark"], "conflicts": carried.conflicts }),
                )
                .await
                .ok();
        }
        // After the carry: the working copy it builds starts from the base's tree,
        // which would drop what entering the environment writes before it.
        let recorded = Recorded::from_spec(spec);
        let home_dir = host_home();
        let machine = Machine {
            home: home_dir.as_deref(),
            data_dir: &self.data_dir,
        };
        let tree_env = environment::of(
            recorded.environment.as_deref(),
            &checkout,
            &recorded.tools,
            &machine,
        )?;
        let tree_env = tree_env.as_ref();
        {
            let _turn = mirror_turn.lock().await;
            exclude_entered(&mirror, tree_env)?;
        }
        tree_env.enter(&checkout)?;

        self.client
            .event(
                run_id,
                "checkout",
                json!({ "path": checkout, "base": base, "bookmark": base_bookmark }),
            )
            .await
            .ok();
        prepared.lap(Step::Checkout);

        // The run has a home of its own, gone with the run. It and the sandbox come
        // before the first command that runs the checkout's code, setup included.
        let home = run_home(&self.data_dir, run_id)?;
        let cache = repo_cache(&self.data_dir, spec);
        let confine = confinement(
            spec,
            &TurnPaths {
                workdir: &checkout,
                home: &home,
                artifact_dir: &artifact_dir,
                mirror: Some(&repo_path),
                cache: cache.as_deref(),
            },
            &self.data_dir,
            tree_env,
            &recorded,
        )?;
        prepared.lap(Step::Environment);
        let vcs = vcs.confined(confine.clone());
        let in_tree = InTree {
            checkout: &checkout,
            artifact_dir: &artifact_dir,
            watch,
            confine: confine.as_ref(),
            env: tree_env,
        };
        let conflicts = carried.as_ref().map_or(&[][..], |c| &c.conflicts[..]);
        let setup_turn = SetupTurn {
            run_id,
            spec,
            watch,
            command: &recorded.setup,
            conflicts,
            checkout: &checkout,
            vcs: &vcs,
            start: &base,
            mirror: &mirror,
            mirror_turn: &mirror_turn,
            scaffold,
        };
        let Some(setup_note) = self.run_setup(&in_tree, setup_turn).await? else {
            return Ok(());
        };
        if !recorded.setup.trim().is_empty() {
            prepared.lap(Step::Setup);
        }

        // Its login files go however this function ends, after the hand-back has
        // read them.
        let login = LoginFiles::new(spec, &home);
        let env = agent_env(
            spec,
            &checkout,
            &self.data_dir,
            &home,
            confine.as_ref(),
            tree_env,
        )?;
        let host_login = HostLogin::take(
            spec,
            &home,
            &login_cache(spec, &self.data_dir),
            host_home().as_deref(),
        );
        let run_tools = match self.prepare_tools(spec, adapter, &home).await? {
            Ok(run_tools) => run_tools,
            Err(error) => {
                // As for a failed setup: the scaffolding goes before the
                // server hears, since it starts the task's next turn at once.
                if let Some(merge) = scaffold.take() {
                    let _turn = mirror_turn.lock().await;
                    let _ = mirror.abandon(&merge);
                }
                return self.stop_without_tools(run_id, watch, &error).await;
            }
        };
        let redactor = Redactor::new(spec, &env);
        // Stopped before the hand-back, so it never writes a login file back
        // after the hand-back read it or `LoginFiles` removed it.
        let login_sync = LoginSync::spawn(
            self.client.clone(),
            format!("runs/{run_id}"),
            spec,
            &home,
            redactor.clone(),
        );
        self.write_skills(spec, &checkout)?;
        write_memories(spec, &checkout)?;
        let agent_name = spec["agent_name"].as_str().unwrap_or_default();
        let mut message = adapter::message_for(agent_name, &input_path, &checkout);
        if resumed {
            message.push_str(unfinished_note());
        }
        if !conflicts.is_empty() {
            message.push_str(&conflict_note(
                spec["repo_base_bookmark"].as_str().unwrap_or("main"),
                conflicts,
            ));
        }
        message.push_str(&setup_note);

        // Every adapter goes through the same spawn path, the fake one included:
        // a test that does not exercise the real plumbing proves nothing about it.
        let system_prompt = format!(
            "{system_prompt}{}",
            adapter::repo_instructions(adapter, &checkout)
        );
        let prompt_file = adapter::write_system_prompt(&artifact_dir, &system_prompt)?;
        let session = adapter::Session {
            id: run_id,
            home: &home,
            pass: adapter::Pass::First,
        };
        let invocation = adapter::invocation(
            adapter,
            &model,
            &prompt_file,
            &message,
            run_tools.as_ref(),
            run_tools.as_ref().map(|_| &session),
        )?;
        let (invocation, confine) = confine_invocation(invocation, confine)?;
        // The base is resolved once, before the agent starts: from here on the
        // live diff only reads the checkout with git, never with jj.
        let resolved = {
            let _turn = mirror_turn.lock().await;
            vcs.resolve(&base)
        };
        let live_diff = match resolved {
            Ok(commit) => LiveDiffSource::new(&checkout, &commit, confine.clone()).await,
            Err(error) => {
                tracing::debug!(run_id, %error, "could not resolve the live diff's base");
                None
            }
        };
        if live_diff.is_none() {
            tracing::info!(run_id, checkout = %checkout.display(), "git cannot read this checkout; no live diff for this run");
        }
        prepared.lap(Step::Home);
        self.say_prepared(run_id, prepared).await;
        let started = Instant::now();
        let mut outcome = self
            .spawn_and_stream(
                run_id,
                &checkout,
                &artifact_dir,
                &invocation,
                &system_prompt,
                &message,
                &env,
                wall_clock,
                live_diff.clone(),
                &redactor,
                watch,
                confine.as_ref(),
            )
            .await;
        // The second try and the reminder need the login files, so they come
        // before those go. A restore that fails ends the turn after the
        // hand-back, so the login files still go back.
        let mut restored = Ok(());
        if let (Ok(outcome), Some(tools)) = (outcome.as_mut(), run_tools.as_ref()) {
            let pass = ReminderPass {
                adapter,
                model: &model,
                prompt_file: &prompt_file,
                tools,
                mcp_url: spec["mcp_url"].as_str().unwrap_or_default(),
                mcp_token: spec["mcp_token"].as_str().unwrap_or_default(),
                home: &home,
                first: &invocation,
                workdir: &checkout,
                artifact_dir: &artifact_dir,
                system_prompt: &system_prompt,
                env: &env,
                redactor: &redactor,
                confine: confine.as_ref(),
                wall_clock_minutes: wall_clock,
                started,
                changed: false,
                live_diff,
                login_sync: login_sync.as_ref(),
            };
            self.try_again_if_cut_off(run_id, watch, outcome, &pass)
                .await;
            let changed = may_remind(outcome, watch) && {
                let _turn = mirror_turn.lock().await;
                restored = leave_tracked(&vcs, &checkout, &tracked);
                // An error here only costs the reminder for a commit title:
                // the ending reads the checkout again and fails the turn if
                // jj still cannot answer.
                restored.is_ok()
                    && vcs
                        .changed_paths(&checkout, &base)
                        .is_ok_and(|paths| !paths.is_empty())
            };
            let pass = ReminderPass { changed, ..pass };
            self.remind_if_owed(run_id, watch, outcome, pass).await;
        }
        if let Some(login_sync) = login_sync {
            login_sync.stop().await;
        }
        self.hand_back(&format!("runs/{run_id}"), spec, &home).await;
        if let Some(host_login) = &host_login {
            host_login.keep(&home);
        }
        drop(login);
        restored?;
        let mut outcome = outcome?;
        // A stopped run publishes nothing: the server has already ended it,
        // and the task may have moved on.
        watch.go_on()?;

        // The team is named in the workflow, so the commit carries the agent's
        // own name: `Test Author` becomes `hulahoop-dev-test-author`.
        let agent_name = spec["commit_agent_name"].as_str();
        let author_name = hulahoop_core::commit_name(spec["commit_app_slug"].as_str(), agent_name);
        let author_email = hulahoop_core::commit_email(
            spec["commit_app_id"].as_str(),
            spec["commit_app_slug"].as_str(),
            agent_name,
        );
        let turn = mirror_turn.lock().await;
        leave_tracked(&vcs, &checkout, &tracked)?;
        vcs.set_working_copy_author(&checkout, &author_name, &author_email)
            .with_context(|| {
                format!(
                    "the loop could not take ownership of the commit as {}; refusing to produce a commit under somebody else's name",
                    author_name
                )
            })?;
        // A turn that left the checkout alone publishes no head: the next turn
        // in line still starts from the last head that carried a change.
        let left = ending::left(&vcs, &checkout, &base);
        if let Some((kind, error)) = left.error() {
            outcome.stopped(kind, error);
        }
        let touched = left.touched();
        let mut changed = left.publishable();
        // A commit with no message cannot be pushed and reads as noise in `jj log`.
        // The author says who; the subject the agent gave the turn says what it
        // changed, so every turn on a task reads differently in the log. A turn
        // that gave none falls back to the task's title.
        if changed {
            // The title the agent named with `name_commit`; nothing is read
            // from its closing message.
            let named = match self.client.turn_result(run_id).await {
                Ok(result) => result.commit_title.filter(|title| !title.trim().is_empty()),
                Err(error) => {
                    tracing::warn!(%error, run_id, "could not ask for the turn's commit title");
                    None
                }
            };
            let subject = named.unwrap_or_else(|| {
                spec["issue"]["title"]
                    .as_str()
                    .filter(|title| !title.trim().is_empty())
                    .unwrap_or("Work on the task")
                    .to_string()
            });
            vcs.describe_as(&checkout, &subject, &author_name, &author_email)
                .with_context(|| "describing the commit")?;
        }
        drop(turn);
        // A head that fails a format check in CI is a head nobody can merge,
        // so the loop formats the tree before it records the diff.
        InTree {
            checkout: &checkout,
            artifact_dir: &artifact_dir,
            watch,
            confine: confine.as_ref(),
            env: tree_env,
        }
        .format(&recorded.format);
        watch.go_on()?;
        meter.disk_after(dir_size(&checkout));
        let turn = mirror_turn.lock().await;
        let (told, error) = ending::told(&vcs, &checkout, &base);
        if let Some(error) = error {
            if changed {
                outcome.stopped(StopKind::RunnerError, ending::unread(&error));
                changed = false;
            } else {
                tracing::warn!(run_id, %error, "could not read the turn's commit");
            }
        }
        let size = diff::summarize(&told.diff);

        // The bookmark the server will resolve later. It is created here because
        // only the checkout knows the commit id. A workspace shares the mirror's
        // repository, so the bookmark is already in the mirror; a pull request
        // job pushes it from there.
        if changed {
            let name = format!("issue/{issue_id}/head/{attempt}");
            if let Err(error) = vcs.set_bookmark_here(&checkout, &name) {
                outcome.stopped(StopKind::RunnerError, ending::unset(&format!("{error:#}")));
                changed = false;
            }
        }

        // The checkout stays: the task's next turn reuses it, build outputs and
        // all, and it goes when the task is merged, closed or cancelled.
        // Scaffolding and empty commits are litter in everybody's `jj log`: the
        // merge only measured the diff, and a turn that changed nothing published
        // nothing, so its working copy has no reason to outlive it. The next turn
        // brings the stale checkout back with `jj workspace update-stale`. A turn
        // that left conflicts, or that jj could not read, published nothing
        // either, but its work stays in its commit for a person to look at. Both go before the run is reported:
        // the server starts the task's next turn the moment it hears, and that
        // turn must find the mirror as this one leaves it.
        if !touched {
            if let Some(commit) = &told.commit {
                let _ = mirror.abandon(commit);
            }
        }
        if let Some(merge) = scaffold.take() {
            let _ = mirror.abandon(&merge);
        }
        drop(turn);

        let status = run_status(&outcome);

        let artifact_limit_hit = dir_size(&artifact_dir) > hulahoop_core::ARTIFACT_LIMIT_BYTES;

        self.post_completion(
            run_id,
            meter.attach(json!({
                "status": status,
                "exit_code": outcome.exit_code,
                "error": outcome.error,
                "stop_kind": outcome.stop.map(StopKind::as_str),
                "diff": told.diff,
                "changed_paths": told.paths,
                "commit": if changed { told.commit } else { None },
                "body": outcome.final_text,
                "reminded": outcome.reminded,
                "tried_again": outcome.tried_again,
                "session_expired": outcome.session_expired,
                "plan": read_plan(&artifact_dir),
                "artifact_limit_hit": artifact_limit_hit,
                "commit_name": told.author.0,
                "commit_email": told.author.1,
                "transcript": transcript_tail(&outcome),
                "sandbox": sandbox_report(confine.as_ref()),
                "environment_files": tree_env.defining_files(),
                "additions": size.added,
                "deletions": size.removed,
            })),
        )
        .await?;
        Ok(())
    }

    /// One heartbeat for the agent `pid`; the watch hears the reply.
    pub(super) async fn beat(&self, run_id: &str, pid: i64, watch: &RunWatch) {
        if let Ok(beat) = self.client.heartbeat(run_id, Some(pid), Some(pid)).await {
            watch.heard(run_id, &beat);
        }
    }

    /// Hand back a login the harness refreshed, before the home it is in
    /// goes. Best effort: a failed hand-back costs a sign-in later,
    /// never this run. The login itself is never logged.
    pub(super) async fn hand_back(&self, owner: &str, spec: &Value, home: &Path) {
        let Some((refresh, entry)) = refreshed_login(spec, home) else {
            return;
        };
        let body = json!({ "connector": refresh.connector, "row": refresh.row, "entry": entry });
        match self.client.hand_back_credential(owner, body).await {
            Ok(()) => {
                tracing::info!(owner, connector = %refresh.connector, "handed back a refreshed login")
            }
            Err(error) => tracing::warn!(owner, %error, "could not hand back a refreshed login"),
        }
    }

    /// Runs the harness in `checkout` and streams what it says into the run's
    /// transcript, until it ends, is stopped or runs out of time.
    #[allow(clippy::too_many_arguments)]
    #[expect(
        clippy::too_many_lines,
        reason = "longer than the limit when it was set; split it"
    )]
    pub(super) async fn spawn_and_stream(
        &self,
        run_id: &str,
        checkout: &Path,
        artifact_dir: &Path,
        invocation: &adapter::Invocation,
        system_prompt: &str,
        message: &str,
        env: &[(String, String)],
        wall_clock_minutes: i64,
        live_diff: Option<LiveDiffSource>,
        redactor: &Redactor,
        watch: &RunWatch,
        confine: Option<&Confinement>,
    ) -> Result<Outcome> {
        let meter = &watch.meter;
        let pid_slot = Arc::new(AtomicI64::new(0));
        let pgid_slot = Arc::new(AtomicI64::new(0));
        let (line_tx, mut line_rx) = mpsc::unbounded_channel::<(String, String)>();

        // The transcript shows the task message from here, whichever harness
        // runs: not every one echoes it. Best-effort, like the stdout lines.
        let _ = self
            .client
            .event(
                run_id,
                "prompt",
                json!({ "text": redactor.redact(message) }),
            )
            .await;

        let mut child = adapter::spawn(invocation, checkout, env, confine, Some(meter))?;
        let pid = child.id() as i64;
        pid_slot.store(pid, Ordering::SeqCst);
        pgid_slot.store(pid, Ordering::SeqCst);
        tracing::info!(run_id, pid, program = %invocation.program, "agent started");

        // The agent leads its own process group, and everything it starts is in
        // it: sampling the group on every heartbeat is what the run used. The
        // group is killed if the server stops the run.
        watch.enter(pid);
        meter.agent_is(pid);
        meter.agent_runs(true);
        meter.sample(pid);
        self.beat(run_id, pid, watch).await;

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow!("agent has no stdout"))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| anyhow!("agent has no stderr"))?;

        // stdout carries JSONL events; stderr carries the agent's own noise.
        let tx_stdout = line_tx.clone();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let _ = tx_stdout.send(("stdout".into(), line));
            }
        });
        let tx_stderr = line_tx.clone();
        thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                let _ = tx_stderr.send(("stderr".into(), line));
            }
        });
        drop(line_tx);

        let wall_clock = Duration::from_secs((wall_clock_minutes as u64).saturating_mul(60));
        let started = Instant::now();
        let mut transcript = Transcript {
            forbidden: vec![system_prompt.to_string(), message.to_string()],
            ..Default::default()
        };
        let mut outcome = Outcome::default();

        let heartbeat_every = Duration::from_secs(hulahoop_core::HEARTBEAT_INTERVAL_SECS as u64);
        let mut next_heartbeat = Instant::now() + heartbeat_every;
        let mut room = RoomClock::default();
        // The transcript is an artifact the review screen reads, so it is written
        // where the server expects it while the run is still going.
        // A reminder pass adds to the first pass's transcript.
        let agent_log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(artifact_dir.join("agent.jsonl"))
            .ok()
            .map(|file| Arc::new(Mutex::new(BufWriter::new(file))));
        let mut log_bytes = 0usize;
        let mut artifact_limit_hit = false;

        // The working diff is taken every few seconds while the agent works, so
        // a person can watch the change grow. It runs beside this loop, so the
        // heartbeat and the output never wait on it; dropping it stops it.
        let _live_diff = live_diff.map(|source| {
            live::spawn(
                self.client.clone(),
                run_id.to_string(),
                source,
                Duration::from_secs(hulahoop_core::LIVE_DIFF_INTERVAL_SECS),
                Duration::from_secs(hulahoop_core::LIVE_DIFF_TIMEOUT_SECS),
            )
        });

        loop {
            let wait = next_heartbeat.saturating_duration_since(Instant::now());
            tokio::select! {
                message = line_rx.recv() => {
                    match message {
                        Some((stream, line)) => {
                            log_bytes += line.len();
                            // Nothing the agent printed leaves the runner with
                            // the run's own keys or tokens in it.
                            let line = redactor.redact(&line);
                            if stream == "stdout" {
                                if let Some(log) = &agent_log {
                                    use std::io::Write;
                                    if let Ok(mut handle) = log.lock() {
                                        let _ = writeln!(handle, "{line}");
                                        let _ = handle.flush();
                                    }
                                }
                            }
                            if stream == "stdout" {
                                transcript.feed(&line);
                                self.say_first_words(run_id, &watch.first_words, &transcript).await;
                            }
                            outcome.lines.push(line.clone());
                            let _ = self
                                .client
                                .event(run_id, if stream == "stdout" { "stdout" } else { "stderr" }, json!({ "line": line }))
                                .await;
                        }
                        None => break,
                    }
                }
                _ = time::sleep(wait) => {
                    meter.sample(pid);
                    self.beat(run_id, pid, watch).await;
                    room.tick(watch, heartbeat_every);
                    next_heartbeat = Instant::now() + heartbeat_every;
                }
            }
            match out_of_time(started.elapsed(), room.waited(), wall_clock) {
                Some(StopKind::RoomWait) => {
                    kill_run(pid, meter);
                    outcome.stopped(StopKind::RoomWait, room_wait_message());
                    break;
                }
                Some(_) => {
                    outcome.timed_out = true;
                    kill_run(pid, meter);
                    break;
                }
                None => {}
            }
            if let Some((kind, stop)) = watch.memory_stop() {
                kill_run(pid, meter);
                outcome.stopped(kind, stop.to_string());
                break;
            }
            if watch.is_out_of_disk() {
                kill_run(pid, meter);
                outcome.stopped(StopKind::Disk, DISK_NEARLY_FULL.to_string());
                break;
            }
            if log_bytes as u64 > hulahoop_core::ARTIFACT_LIMIT_BYTES {
                artifact_limit_hit = true;
                kill_run(pid, meter);
                outcome.stopped(
                    StopKind::OutputLimit,
                    format!(
                        "the run wrote more than {} MB of output and was stopped",
                        hulahoop_core::ARTIFACT_LIMIT_BYTES / (1024 * 1024)
                    ),
                );
                break;
            }
        }
        meter.agent_runs(false);
        watch.first_words.forget();
        outcome.waited = room.waited();

        if outcome.timed_out {
            outcome.stopped(
                StopKind::Timeout,
                format!(
                    "the agent did not finish within {wall_clock_minutes} minutes and was stopped"
                ),
            );
        }

        // One last sample before the agent is reaped: until then it is still in
        // the table, with the CPU time of every child it reaped itself.
        meter.sample(pid);
        // Drain whatever the process wrote between the last read and its exit.
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) => time::sleep(Duration::from_millis(100)).await,
                Err(error) => {
                    watch.leave();
                    return Err(error.into());
                }
            }
        };
        // The agent's group is gone, and its number free for the system to
        // hand out again: neither this runner nor a cancel on the server may
        // signal it from now on.
        watch.leave();
        let _ = self.client.heartbeat(run_id, Some(0), Some(0)).await;
        outcome.exit_code = status.and_then(|s| s.code()).map(i64::from);
        if outcome.exit_code != Some(0) && outcome.error.is_none() && !outcome.timed_out {
            let tail: Vec<&str> = outcome
                .lines
                .iter()
                .rev()
                .take(15)
                .map(String::as_str)
                .collect();
            outcome.quit = true;
            outcome.session_expired = tail.iter().any(|line| credential::session_expired(line));
            let tail: Vec<&str> = tail.into_iter().rev().collect();
            let (kind, error) = harness_ending(status, &tail);
            outcome.stopped(kind, error);
        }
        // The body is the handover, shown to people. Nothing is read out of
        // it: the turn's result comes from its tool calls.
        outcome.final_text = transcript.final_text();
        if artifact_limit_hit {
            // Complete_run rejects an over-limit artifact dir on its own, but the
            // runner is the one that saw the size grow.
            if outcome.error.is_none() {
                outcome.stopped(StopKind::OutputLimit, "artifact limit reached".into());
            }
        }
        Ok(outcome)
    }

    /// Asks a turn once more, in the same harness session, for the tool call
    /// it owed: a verdict or a question always, and a commit title when it
    /// changed files. Nothing is read from its closing message instead.
    ///
    /// Only a turn with tools that ended cleanly is asked. Tools that no
    /// longer answer fail the run as a failure of the host. The reminder
    /// pass itself never fails the run: whatever is still missing, the
    /// server decides what that means.
    pub(super) async fn remind_if_owed(
        &self,
        run_id: &str,
        watch: &RunWatch,
        outcome: &mut Outcome,
        pass: ReminderPass<'_>,
    ) {
        if !may_remind(outcome, watch) {
            return;
        }
        let recorded = match self.client.turn_result(run_id).await {
            Ok(recorded) => recorded,
            Err(error) => {
                tracing::warn!(%error, run_id, "could not ask what the turn recorded; not reminding it");
                return;
            }
        };
        let given = |value: &Option<String>| value.as_deref().is_some_and(|v| !v.trim().is_empty());
        let owes_result =
            !given(&recorded.verdict) && !given(&recorded.question) && !given(&recorded.return_to);
        let owes_title = pass.changed && !given(&recorded.commit_title);
        if !owes_result && !owes_title {
            return;
        }
        if let Err(reason) = tools::check(
            self.client.http(),
            pass.mcp_url,
            pass.mcp_token,
            tools::VERDICT_TOOL,
        )
        .await
        {
            outcome.stopped(
                StopKind::ToolsUnreachable,
                tools::unreachable_error(&reason),
            );
            return;
        }
        let message = adapter::reminder_message(owes_result, owes_title);
        let session = adapter::Session {
            id: run_id,
            home: pass.home,
            pass: adapter::Pass::Reminder,
        };
        let invocation = match adapter::invocation(
            pass.adapter,
            pass.model,
            pass.prompt_file,
            &message,
            Some(pass.tools),
            Some(&session),
        ) {
            // The first pass already found the program inside the sandbox.
            Ok(invocation) => adapter::Invocation {
                program: pass.first.program.clone(),
                ..invocation
            },
            Err(error) => {
                tracing::warn!(%error, run_id, "could not build the reminder");
                return;
            }
        };
        let used = pass.started.elapsed().saturating_sub(outcome.waited);
        let used = (used.as_secs() / 60) as i64;
        let minutes =
            hulahoop_core::TOOL_REMINDER_MINUTES.min((pass.wall_clock_minutes - used).max(1));
        outcome.reminded = true;
        let reminder = self
            .spawn_and_stream(
                run_id,
                pass.workdir,
                pass.artifact_dir,
                &invocation,
                pass.system_prompt,
                &message,
                pass.env,
                minutes,
                None,
                pass.redactor,
                watch,
                pass.confine,
            )
            .await;
        match reminder {
            Ok(reminder) => {
                if reminder.exit_code != Some(0) || reminder.error.is_some() {
                    tracing::warn!(run_id, error = ?reminder.error, "the reminder pass did not end cleanly");
                }
                outcome.lines.extend(reminder.lines);
                if outcome.final_text.trim().is_empty() {
                    outcome.final_text = reminder.final_text;
                }
            }
            Err(error) => tracing::warn!(%error, run_id, "the reminder pass could not run"),
        }
    }
}

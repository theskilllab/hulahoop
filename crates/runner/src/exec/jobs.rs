//! Jobs the server queues that are not turns: fetching, preflight, bookmarks,
//! cleanup, landing and reference copies.

use super::first_commit::create_base;
use super::*;
use crate::environment::{self, Machine, Tools};
use crate::vcs::history::HistoryHead;
use std::{env, fs};
use tokio::runtime::Handle;
use tokio::task;

/// Where a repository's README may be, in the order they are tried.
pub(super) const README_NAMES: [&str; 5] = [
    "README.md",
    "README",
    "README.rst",
    "README.txt",
    "readme.md",
];

/// Deletes a task's checkout once no turn will use it: the workspace is
/// forgotten in the mirror and its directory removed. The path is derived from
/// the project and task ids in the payload, and only a real directory below the
/// data directory's `checkouts/` may go this way, so a wrong payload cannot
/// delete anything else. A checkout that is already gone is not an error:
/// there is nothing left to do.
pub(super) fn job_cleanup(data_dir: &Path, spec: &Value) -> Result<Value> {
    let payload = &spec["payload"];
    let checkout = owned_checkout(data_dir, &payload["project_id"], &payload["issue_id"])?;
    let mirror = PathBuf::from(spec["repo_path"].as_str().unwrap_or_default().trim());
    match Vcs::detect(&mirror) {
        Ok(mirror) => mirror.remove_workspace(&checkout)?,
        Err(_) => {
            if checkout.exists() {
                fs::remove_dir_all(&checkout)
                    .with_context(|| format!("removing {}", checkout.display()))?;
            }
        }
    }
    Ok(json!({ "removed": checkout }))
}

/// Deletes a repository's mirror after its url changed, so the next job or
/// run clones the new url instead of fetching the old one. Only a
/// `mirrors/<repository id>` directory may go this way: the mirror the server
/// names has to be exactly that, an absolute path with no `..` in it, and
/// without a name the one under this runner's data directory is used. A mirror
/// that is already gone is not an error.
pub(super) async fn job_forget_mirror(data_dir: &Path, spec: &Value) -> Result<Value> {
    use std::path::Component;
    let id = spec["repo_id"]
        .as_str()
        .and_then(|raw| uuid::Uuid::parse_str(raw.trim()).ok())
        .context("the server named no repository whose mirror to forget")?;
    let named = spec["repo_path"].as_str().unwrap_or_default().trim();
    let mirror = if named.is_empty() {
        contract::mirror_dir(data_dir, &id)
    } else {
        PathBuf::from(named)
    };
    let plain = mirror
        .components()
        .all(|part| matches!(part, Component::RootDir | Component::Normal(_)));
    if !mirror.is_absolute()
        || !plain
        || !mirror.ends_with(Path::new("mirrors").join(id.to_string()))
    {
        bail!(
            "refusing to delete {}: a mirror is mirrors/<repository id> under the data directory",
            mirror.display()
        );
    }
    // Every run with a checkout of the mirror finishes first.
    let in_use = mirror_use(&mirror);
    let _alone = in_use.write().await;
    let lock = mirror_lock(&mirror);
    let _turn = lock.lock().await;
    match fs::symlink_metadata(&mirror) {
        Ok(meta) if meta.is_dir() => {
            fs::remove_dir_all(&mirror).with_context(|| format!("removing {}", mirror.display()))?
        }
        Ok(_) => {
            fs::remove_file(&mirror).with_context(|| format!("removing {}", mirror.display()))?
        }
        Err(_) => {}
    }
    // The repository's build cache and reference copy go with it: they were
    // only ever for its runs.
    let _ = fs::remove_dir_all(data_dir.join("cache").join(id.to_string()));
    let _ = fs::remove_dir_all(contract::reference_dir(data_dir, &id));
    Ok(json!({ "removed": mirror }))
}

/// Lands a merge made without a pull request: the repository's base bookmark
/// moves forward to the merged head in the mirror and is pushed to the remote,
/// so the next fetch finds the merge there instead of undoing it. A base that
/// moved on since the head was made cannot be moved to it without dropping
/// work, so that is refused and reported.
pub(super) fn job_land(repo_path: &Path, spec: &Value) -> Result<Value> {
    let base = spec["base_bookmark"].as_str().unwrap_or("main").trim();
    let revision = spec["payload"]["revision"]
        .as_str()
        .unwrap_or_default()
        .trim();
    if base.is_empty() || revision.is_empty() {
        bail!("a landing needs the repository's base bookmark and the merged revision");
    }
    let vcs = Vcs::detect(repo_path)?;
    let landed = vcs.advance_bookmark(base, revision).with_context(|| {
        format!("{base} could not move forward to {revision}; it has work the merged head does not")
    })?;
    let mut command = Command::new("jj");
    command
        .args(["git", "push", "--bookmark", base])
        .current_dir(repo_path);
    if let Some(token) = spec["clone_token"].as_str() {
        command.envs(git_auth(token));
    }
    let output = output_within(&mut command, NETWORK_TIMEOUT).context("running jj git push")?;
    if !output.status.success() {
        bail!(
            "pushing {base} to the repository's remote failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(json!({ "base_revision": landed }))
}

impl Executor {
    pub(super) async fn run_job_apart(&self, job: Value) -> Result<()> {
        let executor = self.clone();
        task::spawn_blocking(move || Handle::current().block_on(executor.run_job(job)))
            .await
            .map_err(|error| anyhow!("the job's task failed: {error}"))?
    }

    /// Brings every reference copy of the run's project onto its repository's
    /// newest base, fetching (or cloning) each sibling's mirror first. A copy
    /// that cannot be prepared never fails the run: the `references` event says
    /// which were made and which were not.
    pub(super) async fn prepare_references(&self, run_id: &str, spec: &Value) {
        let Some(entries) = spec["project_repos"].as_array().filter(|e| !e.is_empty()) else {
            return;
        };
        let (mut ready, mut failed) = (Vec::new(), Vec::new());
        for entry in entries {
            let name = entry["name"].as_str().unwrap_or_default();
            match self.prepare_reference(entry).await {
                Ok(()) => ready.push(json!(name)),
                Err(error) => {
                    tracing::warn!(run_id, repo = name, "no reference copy: {error:#}");
                    failed.push(json!({ "name": name, "error": format!("{error:#}") }));
                }
            }
        }
        self.client
            .event(
                run_id,
                "references",
                json!({ "ready": ready, "failed": failed }),
            )
            .await
            .ok();
    }

    /// One repository's reference copy, on its newest base.
    pub(super) async fn prepare_reference(&self, entry: &Value) -> Result<()> {
        let id = entry["repo_id"]
            .as_str()
            .and_then(|raw| uuid::Uuid::parse_str(raw).ok())
            .context("the entry names no repository")?;
        // The run's own mirror was fetched a moment ago.
        let mirror = if entry["own"].as_bool() == Some(true) {
            PathBuf::from(entry["repo_path"].as_str().unwrap_or_default())
        } else {
            host_repository(entry).await?
        };
        let lock = mirror_lock(&mirror);
        let _turn = lock.lock().await;
        let vcs = Vcs::detect(&mirror)?;
        vcs.ensure_vcs()?;
        let bookmark = entry["base_bookmark"].as_str().unwrap_or("main");
        let revision = vcs
            .newest_base(bookmark)
            .with_context(|| format!("bookmark {bookmark} does not exist in the repository"))?;
        vcs.refresh_reference(&contract::reference_dir(&self.data_dir, &id), &revision)
    }

    pub(super) async fn run_job(&self, mut envelope: Value) -> Result<()> {
        // Lumi reaches MCP at the address this runner reaches the server, as a
        // run does.
        if envelope["spec"]["kind"] == "lumi" {
            envelope["spec"]["mcp_url"] = json!(self.client.mcp_url());
        }
        let job = &envelope["job"];
        let spec = &envelope["spec"];
        let job_id = job["id"].as_str().context("job has no id")?.to_string();
        let kind = spec["kind"].as_str().unwrap_or_default().to_string();

        // A cleanup and a forgotten mirror only delete; cloning or fetching the
        // mirror first would be work for nothing. Every other job works from an
        // up-to-date mirror, and one that cannot have it fails with the reason.
        let result = match kind.as_str() {
            "cleanup" => {
                // A run still finishing in the checkout (one the server has
                // cancelled a moment ago) keeps it until it is done. Forgetting the
                // workspace is an operation in the mirror, which a live run of
                // another task may be changing too.
                let mirror = spec["repo_path"].as_str().unwrap_or_default().trim();
                match owned_checkout(
                    &self.data_dir,
                    &spec["payload"]["project_id"],
                    &spec["payload"]["issue_id"],
                ) {
                    Ok(checkout) => {
                        let in_use = checkout_lock(&checkout);
                        let _in_checkout = in_use.lock().await;
                        let lock = mirror_lock(Path::new(mirror));
                        let _turn = lock.lock().await;
                        job_cleanup(&self.data_dir, spec)
                    }
                    Err(error) => Err(error),
                }
            }
            "forget_mirror" => job_forget_mirror(&self.data_dir, spec).await,
            _ => match host_repository(spec).await {
                Ok(repo_path) => match kind.as_str() {
                    "fetch" => {
                        let lock = mirror_lock(&repo_path);
                        let _turn = lock.lock().await;
                        self.job_fetch(&repo_path, spec).await
                    }
                    "land" => {
                        // Landing moves a bookmark in the mirror, which a fetch
                        // in the other lane or a live run must not interleave with.
                        let lock = mirror_lock(&repo_path);
                        let _turn = lock.lock().await;
                        job_land(&repo_path, spec)
                    }
                    "preflight" => self.job_preflight(&repo_path, spec, &job_id).await,
                    "bookmark" => {
                        let lock = mirror_lock(&repo_path);
                        let _turn = lock.lock().await;
                        self.job_bookmark(&repo_path, spec).await
                    }
                    "open_pr" => self.job_open_pr(&repo_path, spec).await,
                    "review_pr" => job_review_pr(spec).await,
                    "watch_checks" => job_watch_checks(spec).await,
                    "lumi" => self.job_lumi(&repo_path, spec, &job_id).await,
                    other => Err(anyhow!("unknown job kind {other}")),
                },
                Err(error) => Err(error),
            },
        };

        if kind == "lumi" {
            if let Ok(id) = uuid::Uuid::parse_str(&job_id) {
                let _ = fs::remove_dir_all(self.data_dir.join("home/lumi").join(id.to_string()));
            }
        }
        match result {
            Ok(value) => self.client.complete_job(&job_id, value, None).await?,
            Err(error) => {
                self.client
                    .complete_job(&job_id, Value::Null, Some(error.to_string()))
                    .await?
            }
        }
        Ok(())
    }

    pub(super) async fn job_fetch(&self, repo_path: &Path, span: &Value) -> Result<Value> {
        let vcs = Vcs::detect(repo_path)?;
        vcs.ensure_vcs()?;
        vcs.fetch()?;
        let base_bookmark = span["base_bookmark"].as_str().unwrap_or("main");
        let mut revision = fetched_base(&vcs, base_bookmark)?;
        if revision.is_empty() && create_base(repo_path, span, base_bookmark)? {
            vcs.fetch()?;
            revision = fetched_base(&vcs, base_bookmark)?;
        }
        if revision.is_empty() {
            return Err(anyhow!(
                "bookmark {base_bookmark} does not exist in the repo; set it in the repo, then fetch again"
            ));
        }
        // The recorded base can be ahead of what the remote says: a landing was
        // recorded after the remote answered an earlier fetch, or the remote
        // lags. Reporting that, and which base it was compared with, lets the
        // server keep the newer base instead of moving it back.
        let recorded = span["base_revision"].as_str().unwrap_or_default().trim();
        let behind = !recorded.is_empty()
            && recorded != revision
            && vcs.is_strict_ancestor(&revision, recorded).unwrap_or(false);
        self.keep_reference(&vcs, span, &revision);
        let readme_line = README_NAMES
            .iter()
            .filter_map(|name| vcs.file_at(&revision, name).ok())
            .find(|text| !text.trim().is_empty())
            .and_then(|text| contract::readme_summary(&text));
        let empty = !vcs.has_files(&revision)?;
        let mut result = json!({
            "base_revision": revision,
            "empty": empty,
            "behind": behind,
            "compared_with": recorded,
            "readme_line": readme_line,
        });
        // A base behind the recorded one is not what the server keeps, so its
        // line would be the wrong one to store.
        if !behind {
            if let Some(history) = fetched_history(&vcs, span, &revision) {
                result["history"] = history;
            }
        }
        Ok(result)
    }

    /// Refreshes the fetched repository's reference copy when its project
    /// keeps one, and removes it when it no longer does. Neither fails a fetch.
    pub(super) fn keep_reference(&self, vcs: &Vcs, span: &Value, revision: &str) {
        let Some(id) = span["repo_id"]
            .as_str()
            .and_then(|raw| uuid::Uuid::parse_str(raw).ok())
        else {
            return;
        };
        let dir = contract::reference_dir(&self.data_dir, &id);
        let kept = if span["reference"].as_bool() == Some(true) {
            vcs.refresh_reference(&dir, revision)
        } else if dir.exists() {
            vcs.remove_reference(&dir)
        } else {
            Ok(())
        };
        if let Err(error) = kept {
            tracing::warn!(dir = %dir.display(), "reference copy not kept: {error:#}");
        }
    }

    pub(super) async fn job_preflight(
        &self,
        repo_path: &Path,
        span: &Value,
        job_id: &str,
    ) -> Result<Value> {
        let payload = &span["payload"];
        let adapter = Adapter::parse(payload["adapter"].as_str().unwrap_or_default())
            .ok_or_else(|| anyhow!("unknown adapter"))?;
        let model = payload["model"].as_str().unwrap_or_default().to_string();

        // The probe runs where the agent will run: on the PATH the repository's
        // environment gives, because a CLI that only exists on the host PATH
        // proves nothing.
        let argv = contract::probe_command(adapter, &model);
        let path = job_tool_path(span, repo_path, &self.data_dir, adapter)?;
        // The probe needs a home and that PATH, and nothing else from the
        // runner. The home is its own, so seeding it never clears the home of
        // a run that is going.
        let id = uuid::Uuid::parse_str(job_id).context("invalid preflight job id")?;
        let home = self.data_dir.join("home/preflight").join(id.to_string());
        fs::create_dir_all(&home)?;
        seed_home(&home);
        let mut env: Vec<(String, String)> = vec![
            ("PATH".into(), path.clone()),
            ("HOME".into(), home.to_string_lossy().to_string()),
            ("NO_COLOR".into(), "1".into()),
        ];
        env.extend(environment::machine_variables(&self.data_dir));
        // The probe runs the repository's CLI: it may read the repository and
        // write only its own home. Inside the sandbox the environment has
        // already been asked, so the CLI runs on the PATH it gave.
        let output = match job_confinement(span, &self.data_dir, &home, &home, &path) {
            Ok(Some(mut confine)) => {
                confine.read_also(repo_path);
                confine.apply(&mut env);
                let tool: Vec<&str> = argv.iter().map(String::as_str).collect();
                confine
                    .command(repo_path, tool[0], &tool[1..])
                    .and_then(|mut command| Ok(command.env_clear().envs(env).output()?))
            }
            Ok(None) => Command::new(&argv[0])
                .args(&argv[1..])
                .current_dir(repo_path)
                .env_clear()
                .envs(env)
                .output()
                .map_err(anyhow::Error::from),
            Err(error) => Err(error),
        };
        let _ = fs::remove_dir_all(&home);

        let (ok, detail) = match output {
            Ok(output) => {
                let text = if output.status.success() {
                    String::from_utf8_lossy(&output.stdout).trim().to_string()
                } else {
                    String::from_utf8_lossy(&output.stderr).trim().to_string()
                };
                let detail = if text.is_empty() {
                    format!("exit {}", output.status)
                } else {
                    text.lines().last().unwrap_or_default().to_string()
                };
                (output.status.success(), detail)
            }
            Err(error) => (false, error.to_string()),
        };

        Ok(json!({
            "agent_id": payload["agent_id"].as_str().unwrap_or_default(),
            "ok": ok,
            "detail": detail,
        }))
    }

    pub(super) async fn job_bookmark(&self, repo_path: &Path, span: &Value) -> Result<Value> {
        let payload = &span["payload"];
        let name = payload["name"]
            .as_str()
            .context("bookmark job needs a name")?;
        let revision = payload["from"].as_str().unwrap_or("main");
        let vcs = Vcs::detect(repo_path)?;
        let resolved = vcs.set_bookmark(name, revision)?;
        Ok(json!({ "revision": resolved }))
    }
}

/// The revision `base` names after a fetch, or empty when it names none. The
/// remote bookmark is the truth; the local one stands in when the repository
/// has no remote.
fn fetched_base(vcs: &Vcs, base: &str) -> Result<String> {
    let remote = format!("{base}@origin");
    Ok(vcs
        .base_revision(&remote)?
        .or(vcs.base_revision(base)?)
        .unwrap_or_default())
}

/// The fetched base's line and the mirror's tags, for the server to tell
/// releases by; nothing when they cannot be read. Releases are a view on the
/// repository, so their failing never fails the fetch that keeps it current.
fn fetched_history(vcs: &Vcs, span: &Value, revision: &str) -> Option<Value> {
    let head = HistoryHead::from_spec(&span["history_head"]);
    vcs.history(revision, head.as_ref())
        .inspect_err(|error| tracing::warn!(revision, "no history in the fetch: {error:#}"))
        .ok()
}

/// The PATH a job that runs a repository's CLI uses: the one the
/// environment the repository records (or the one found at the mirror)
/// gives, else the runner's. The environment is asked from outside the
/// sandbox and never entered: the mirror is the merged tree an agent cannot
/// write, and nothing is written into it. The scripted adapter needs nothing
/// of a repository. A job runs a harness, not the repository's commands, so
/// it is given none of the repository's recorded tools.
pub(super) fn job_tool_path(
    span: &Value,
    repo_path: &Path,
    data_dir: &Path,
    adapter: Adapter,
) -> Result<String> {
    let own = env::var("PATH").unwrap_or_default();
    if adapter == Adapter::Fake {
        return Ok(own);
    }
    let machine = Machine {
        home: None,
        data_dir,
    };
    let tree_env = environment::of(
        span["environment"].as_str(),
        repo_path,
        &Tools::default(),
        &machine,
    )?;
    tree_env.trust(repo_path, None);
    Ok(tree_env.tool_path(repo_path, None).unwrap_or(own))
}

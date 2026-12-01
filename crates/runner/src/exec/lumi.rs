//! Lumi's jobs: asking the model and reading its reply.

use super::*;

/// Lumi's output contract is one JSON object `{reply, proposal?}`. A model
/// that wrapped it in a fence, or answered in prose, still gets through: the
/// words become the reply and there is simply no proposal.
/// Never send raw CLI diagnostics to chat: they may contain keys or prompt text.
pub(super) fn lumi_failure_category(stderr: &str, stdout: &str) -> &'static str {
    let text = format!("{stderr}\n{stdout}").to_lowercase();
    if [
        "unauthorized",
        "authentication",
        "login",
        "invalid api key",
        "api key",
        "oauth",
        "credentials",
    ]
    .iter()
    .any(|word| text.contains(word))
    {
        "authentication failed; check the model connector or renew its login"
    } else if ["rate limit", "too many requests", "429"]
        .iter()
        .any(|word| text.contains(word))
    {
        "provider rate limit; try again later"
    } else if ["insufficient quota", "billing", "credit balance"]
        .iter()
        .any(|word| text.contains(word))
    {
        "provider quota or billing issue"
    } else if [
        "model not found",
        "unknown model",
        "invalid model",
        "model is not available",
    ]
    .iter()
    .any(|word| text.contains(word))
    {
        "model unavailable; check the selected model"
    } else {
        "the harness reported an error; check its model and connector setup"
    }
}

pub(super) fn parse_lumi_reply(text: &str) -> Value {
    let trimmed = text.trim();
    let candidate = if trimmed.starts_with("```") {
        trimmed
            .trim_start_matches("```json")
            .trim_start_matches("```")
            .trim_end_matches("```")
            .trim()
    } else {
        trimmed
    };
    // The object may sit inside prose; take the outermost braces.
    let sliced = match (candidate.find('{'), candidate.rfind('}')) {
        (Some(start), Some(end)) if start < end => &candidate[start..=end],
        _ => candidate,
    };
    if let Ok(value) = serde_json::from_str::<Value>(sliced) {
        if value["reply"].is_string() {
            return json!({
                "reply": value["reply"],
                "proposal": value.get("proposal").cloned().unwrap_or(Value::Null),
            });
        }
    }
    json!({ "reply": trimmed, "proposal": Value::Null })
}

impl Executor {
    /// A second runner lane answers questions while a long agent run is active.
    /// Lumi never edits a checkout, so it can share the data directory safely.
    pub async fn tick_lumi(&self) -> Result<bool> {
        if let Some(job) = self.client.claim_job(true).await? {
            self.run_job_apart(job).await?;
            return Ok(true);
        }
        Ok(false)
    }

    /// One Lumi answer: the workspace's harness, run once with the question and
    /// the snapshot the server packed. The process works from an empty scratch
    /// directory — Lumi reads a snapshot and writes a reply, never the repo —
    /// while the repo's dev shell supplies the PATH the CLI lives on.
    #[expect(
        clippy::too_many_lines,
        reason = "longer than the limit when it was set; split it"
    )]
    pub(super) async fn job_lumi(
        &self,
        repo_path: &Path,
        spec: &Value,
        job_id: &str,
    ) -> Result<Value> {
        let payload = &spec["payload"];
        let adapter = Adapter::parse(payload["adapter"].as_str().unwrap_or_default())
            .ok_or_else(|| anyhow!("unknown adapter"))?;
        let model = payload["model"].as_str().unwrap_or_default();
        let system_prompt = payload["system_prompt"].as_str().unwrap_or_default();
        let mut message = payload["message"].as_str().unwrap_or_default().to_string();
        if let Some(history) = payload["history"].as_array().filter(|h| !h.is_empty()) {
            let lines: Vec<String> = history
                .iter()
                .map(|turn| {
                    format!(
                        "{}: {}",
                        turn["role"].as_str().unwrap_or("user"),
                        turn["text"].as_str().unwrap_or_default()
                    )
                })
                .collect();
            message = format!(
                "Earlier in this conversation:\n\n{}\n\n---\n\n{message}",
                lines.join("\n\n")
            );
        }

        let workdir = PathBuf::from(spec["artifact_dir"].as_str().unwrap_or_default());
        std::fs::create_dir_all(&workdir)?;

        let has_envrc = repo_path.join(".envrc").exists();
        let direnv_home = self.data_dir.join("direnv");
        if has_envrc {
            std::fs::create_dir_all(&direnv_home).ok();
            let _ = Command::new("direnv")
                .arg("allow")
                .arg(repo_path)
                .env("XDG_DATA_HOME", &direnv_home)
                .env("NO_COLOR", "1")
                .output();
        }
        // Each question has a private home: concurrent runners and credential
        // changes cannot replace another question's live login files.
        let id = uuid::Uuid::parse_str(job_id).context("invalid Lumi job id")?;
        let home = self.data_dir.join("home/lumi").join(id.to_string());
        std::fs::create_dir_all(&home)?;
        seed_home(&home);
        let home = std::fs::canonicalize(&home).unwrap_or(home);
        // The repository's own dev shell is asked from outside the sandbox: its
        // `.envrc` is the merged one, in the mirror an agent cannot write.
        let path = if adapter == Adapter::Fake {
            std::env::var("PATH").unwrap_or_default()
        } else {
            dev_shell_path(repo_path, None)
                .unwrap_or_else(|| std::env::var("PATH").unwrap_or_default())
        };
        let mut env: Vec<(String, String)> = vec![
            ("PATH".into(), path),
            ("HOME".into(), home.to_string_lossy().to_string()),
            (
                "TMPDIR".into(),
                std::env::temp_dir().to_string_lossy().to_string(),
            ),
            ("NO_COLOR".into(), "1".into()),
            (
                "XDG_DATA_HOME".into(),
                direnv_home.to_string_lossy().to_string(),
            ),
        ];

        let login = LoginFiles::new(spec, &home);
        apply_credential(&mut env, spec, &home)?;
        let redactor = Redactor::new(spec, &env);
        let prompt_file = adapter::write_system_prompt(&home, system_prompt)?;
        let invocation = adapter::invocation(adapter, model, &prompt_file, &message, None, None)?;
        // Lumi reads a snapshot and writes a reply: its question's directory and
        // its own home are all it may write.
        let raw_path = env
            .iter()
            .find(|(key, _)| key == "PATH")
            .map(|(_, value)| value.clone())
            .unwrap_or_default();
        let confine = job_confinement(spec, &self.data_dir, &workdir, &home, &raw_path)?;
        let (invocation, confine) = confine_invocation(invocation, confine)?;
        if let Some(confine) = &confine {
            confine.apply(&mut env);
        }
        let mut child = adapter::spawn(&invocation, &workdir, &env, confine.as_ref())?;
        let pid = child.id() as i64;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow!("the harness has no stdout"))?;
        // The harness writes auth and model errors to stderr. Drain it while
        // stdout streams to prevent a full pipe from blocking the process.
        // Keep only a bounded in-memory sample for a safe category on failure.
        let stderr = child.stderr.take().context("the harness has no stderr")?;
        let stderr_task = std::thread::spawn(move || {
            let mut sample = String::new();
            let mut reader = BufReader::new(stderr);
            let mut chunk = [0u8; 4096];
            loop {
                use std::io::Read;
                let Ok(size) = reader.read(&mut chunk) else {
                    break;
                };
                if size == 0 {
                    break;
                }
                if sample.len() < 16_384 {
                    let remaining = 16_384 - sample.len();
                    sample.push_str(&String::from_utf8_lossy(&chunk[..size.min(remaining)]));
                }
            }
            sample
        });
        let (line_tx, mut line_rx) = mpsc::unbounded_channel::<String>();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let _ = line_tx.send(line);
            }
        });

        let mut transcript = Transcript {
            forbidden: vec![system_prompt.to_string(), message.clone()],
            ..Default::default()
        };
        let wall_clock = Duration::from_secs((hulahoop_core::LUMI_WALL_CLOCK_MINUTES as u64) * 60);
        let started = Instant::now();
        let mut timed_out = false;
        loop {
            let left = wall_clock.saturating_sub(started.elapsed());
            if left.is_zero() {
                timed_out = true;
                kill_group(pid);
                break;
            }
            tokio::select! {
                line = line_rx.recv() => {
                    match line {
                        Some(line) => transcript.feed(&redactor.redact(&line)),
                        None => break,
                    }
                }
                _ = tokio::time::sleep(left) => {
                    timed_out = true;
                    kill_group(pid);
                    break;
                }
            }
        }
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) => tokio::time::sleep(Duration::from_millis(100)).await,
                Err(error) => break Err(error),
            }
        };
        self.hand_back(&format!("jobs/{job_id}"), spec, &home).await;
        drop(login);
        let status = status?;
        if timed_out {
            bail!(
                "the harness did not answer within {} minutes",
                hulahoop_core::LUMI_WALL_CLOCK_MINUTES
            );
        }
        let stderr = stderr_task.join().unwrap_or_default();
        if !status.success() {
            let category = lumi_failure_category(&stderr, &transcript.haystack());
            bail!("the harness exited with {:?}: {category}", status.code());
        }

        let text = transcript.final_text();
        if text.trim().is_empty() {
            bail!("the harness answered with nothing");
        }
        Ok(parse_lumi_reply(&text))
    }
}

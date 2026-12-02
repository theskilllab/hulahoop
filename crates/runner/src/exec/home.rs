//! A run's home directory and the logins placed in it: what is copied from the
//! host, what the server supplies, and what is handed back.

use super::*;

/// The agent's environment is the v0 boundary: an allowlist, a scratch home, and
/// a checkout. Nothing from the user's shell comes through.
pub(super) fn agent_env(
    spec: &Value,
    checkout: &Path,
    data_dir: &Path,
    home: &Path,
    confine: Option<&Confinement>,
) -> Result<Vec<(String, String)>> {
    seed_home(home);
    let checkout = std::fs::canonicalize(checkout).unwrap_or_else(|_| checkout.to_path_buf());
    let checkout = checkout.as_path();

    // Inside the sandbox the confinement has already asked the dev shell, and
    // `apply` below puts the PATH it can see in place of this one.
    let path = match confine {
        Some(_) => String::new(),
        None => dev_shell_path(checkout, None)
            .unwrap_or_else(|| std::env::var("PATH").unwrap_or_default()),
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
            "HULAHOOP_INPUT".into(),
            spec["input_path"].as_str().unwrap_or_default().into(),
        ),
        (
            "HULAHOOP_CHECKOUT".into(),
            checkout.to_string_lossy().to_string(),
        ),
        (
            "HULAHOOP_RUN_ID".into(),
            spec["run_id"].as_str().unwrap_or_default().into(),
        ),
        (
            "HULAHOOP_AGENT".into(),
            spec["agent_name"].as_str().unwrap_or_default().into(),
        ),
        (
            "HULAHOOP_BASE_BOOKMARK".into(),
            spec["base_bookmark"].as_str().unwrap_or("main").into(),
        ),
        (
            "HULAHOOP_ARTIFACT_DIR".into(),
            spec["artifact_dir"].as_str().unwrap_or_default().into(),
        ),
        // Same allow-list as the runner, so `direnv exec` inside the checkout is
        // authorised even though HOME points at the scratch home.
        (
            "XDG_DATA_HOME".into(),
            data_dir.join("direnv").to_string_lossy().to_string(),
        ),
    ];
    // The fake adapter is a script the developer points at; passing its path
    // through the allowlist keeps `env_clear` honest for real adapters.
    if let Ok(script) = std::env::var("HULAHOOP_FAKE_SCRIPT") {
        env.push(("HULAHOOP_FAKE_SCRIPT".into(), script));
    }
    apply_credential(&mut env, spec, home)?;
    // The commit says who wrote it. jj reads its identity from the environment,
    // so the agent commits under its own name even where the runner's identity is
    // the machine's. The team is named in the workflow, so the commit carries the
    // agent's name: `Test Author` becomes `hulahoop-dev-test-author`.
    let agent_name = spec["commit_agent_name"].as_str();
    env.push((
        "JJ_USER".into(),
        hulahoop_core::commit_name(spec["commit_app_slug"].as_str(), agent_name),
    ));
    env.push((
        "JJ_EMAIL".into(),
        hulahoop_core::commit_email(
            spec["commit_app_id"].as_str(),
            spec["commit_app_slug"].as_str(),
            agent_name,
        ),
    ));
    // An installation token for the run's repository; absent for a repo-less run or a refused mint, because a
    // variable holding an empty credential is worse than one that is not set.
    if let Some(token) = spec["github_token"]
        .as_str()
        .filter(|token| !token.is_empty())
    {
        env.push(("GITHUB_TOKEN".into(), token.to_string()));
        env.push(("GH_TOKEN".into(), token.to_string()));
    }
    // The MCP endpoint and the run token that opens it go together: one without
    // the other is of no use to the agent.
    let mcp_url = spec["mcp_url"].as_str().filter(|url| !url.is_empty());
    let mcp_token = spec["mcp_token"].as_str().filter(|token| !token.is_empty());
    if let (Some(url), Some(token)) = (mcp_url, mcp_token) {
        env.push(("HULAHOOP_MCP_URL".into(), url.to_string()));
        env.push(("HULAHOOP_MCP_TOKEN".into(), token.to_string()));
    }
    if let Some(confine) = confine {
        confine.apply(&mut env);
    }
    Ok(env)
}

/// A run's own harness home, `home/runs/<run id>`, empty, created and made
/// absolute. Runs share the host, so they cannot share a home: one run's
/// connector login would sign another in, its removal would pull the login
/// from under another, and seeding a home clears it under any agent using it.
/// Everything the agent is handed has to be absolute: its working directory is
/// the checkout, so a relative home resolves to nothing and pi reports a
/// missing API key instead of a missing directory. The run id must be a uuid,
/// which also keeps it from naming a path outside `home/runs/`.
pub(super) fn run_home(data_dir: &Path, run_id: &str) -> Result<PathBuf> {
    let id =
        uuid::Uuid::parse_str(run_id).with_context(|| format!("run id {run_id} is not a uuid"))?;
    let home = data_dir.join("home/runs").join(id.to_string());
    // What a killed runner left under this id belongs to no run now.
    if home.exists() {
        std::fs::remove_dir_all(&home)
            .with_context(|| format!("clearing a stale run home at {}", home.display()))?;
    }
    std::fs::create_dir_all(&home)?;
    Ok(std::fs::canonicalize(&home)?)
}

/// Deletes a run's home once the run is over, after the hand-back has read
/// it. Best effort: what is left goes when the runner next starts.
pub(super) fn remove_run_home(data_dir: &Path, run_id: &str) {
    if let Ok(id) = uuid::Uuid::parse_str(run_id) {
        let _ = std::fs::remove_dir_all(data_dir.join("home/runs").join(id.to_string()));
    }
}

/// Removes the homes of runs and probes a killed runner left behind. It runs
/// before the runner claims anything, so none of them belongs to live work.
pub fn prune_run_homes(data_dir: &Path) -> usize {
    let mut pruned = 0;
    for kind in ["runs", "preflight"] {
        let Ok(homes) = std::fs::read_dir(data_dir.join("home").join(kind)) else {
            continue;
        };
        for home in homes.flatten() {
            if std::fs::remove_dir_all(home.path()).is_ok() {
                pruned += 1;
            }
        }
    }
    pruned
}

/// The host's own home, where its logins live.
pub(super) fn host_home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// Where host-login runs of this spec's adapter keep a login their harness
/// refreshed, for the next host-login run: `home/<adapter>`, the home every
/// run of the adapter shared before runs had homes of their own.
pub(super) fn login_cache(spec: &Value, data_dir: &Path) -> PathBuf {
    let adapter =
        Adapter::parse(spec["adapter"].as_str().unwrap_or_default()).unwrap_or(Adapter::Pi);
    contract::scratch_home(data_dir, adapter)
}

/// Whether the run signs in with a stored connector rather than the host's
/// own login.
pub(super) fn credential_supplied(spec: &Value) -> bool {
    spec.get("credential").is_some_and(|credential| {
        credential["env"]
            .as_array()
            .is_some_and(|items| !items.is_empty())
            || credential["files"]
                .as_array()
                .is_some_and(|items| !items.is_empty())
    })
}

/// Host-login runs that share the login cache take turns at it.
pub(super) static LOGIN_CACHE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The host's login as a host-login run started with it, and the cache the
/// run's refresh goes back to.
///
/// A harness that refreshes a subscription's token rewrites its login file,
/// and the provider may rotate the refresh token away with it, so the host's
/// own copy can be the stale one. Each run has a home of its own that goes
/// with the run, so a refresh is kept in the adapter's login cache instead,
/// and the next host-login run starts on it when it is newer than the host's.
pub(super) struct HostLogin {
    cache: PathBuf,
    seeded: Vec<(&'static str, Option<String>)>,
}

impl HostLogin {
    /// For a run on the host's login, after its home was seeded from the
    /// host: a newer refresh from the cache replaces the host's file. None for
    /// a run on a stored connector, whose login is handed back to the server.
    pub(super) fn take(
        spec: &Value,
        home: &Path,
        cache: &Path,
        host: Option<&Path>,
    ) -> Option<HostLogin> {
        if credential_supplied(spec) {
            return None;
        }
        let _turn = LOGIN_CACHE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if std::fs::create_dir_all(cache).is_ok() {
            // The shared home of an older runner may hold a connector's login;
            // that is no host login to start a run on.
            if cache.join(CONNECTOR_MARKER).exists() {
                for relative in HOST_LOGIN_FILES {
                    let _ = remove_home_file(cache, relative);
                }
                let _ = std::fs::remove_file(cache.join(CONNECTOR_MARKER));
            }
            for relative in HOST_LOGIN_FILES {
                // Without a host login the run has none: a cached one would
                // outlive the person signing out.
                let Some(host_time) = host
                    .and_then(|host| std::fs::metadata(host.join(relative)).ok())
                    .and_then(|meta| meta.modified().ok())
                else {
                    continue;
                };
                let cached_time = checked_home_path(cache, relative, false)
                    .ok()
                    .flatten()
                    .and_then(|path| std::fs::symlink_metadata(path).ok())
                    .filter(|meta| meta.is_file())
                    .and_then(|meta| meta.modified().ok());
                if cached_time.is_none_or(|cached| cached <= host_time) {
                    continue;
                }
                if let Ok(contents) = read_home_file(cache, relative) {
                    if let Err(error) = replace_home_file(home, relative, &contents) {
                        tracing::warn!(file = relative, %error, "could not start a run on its refreshed login");
                    }
                }
            }
        }
        let seeded = HOST_LOGIN_FILES
            .iter()
            .map(|relative| (*relative, read_home_file(home, relative).ok()))
            .collect();
        Some(HostLogin {
            cache: cache.to_path_buf(),
            seeded,
        })
    }

    /// After the run: a login its harness rewrote goes to the cache, for the
    /// next host-login run. One it left alone changes nothing, so a run that
    /// started before another's refresh never puts the older login back.
    pub(super) fn keep(&self, home: &Path) {
        let _turn = LOGIN_CACHE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for (relative, seeded) in &self.seeded {
            let Ok(now) = read_home_file(home, relative) else {
                continue;
            };
            if seeded.as_deref() == Some(now.as_str()) {
                continue;
            }
            if let Err(error) = replace_home_file(&self.cache, relative, &now) {
                tracing::warn!(file = relative, %error, "could not keep a refreshed host login");
            }
        }
    }
}

/// Writes `contents` as the login file `relative` under `home`, replacing
/// what is there, through no symlink.
pub(super) fn replace_home_file(home: &Path, relative: &str, contents: &str) -> Result<()> {
    let path = safe_home_path(home, relative)?;
    match std::fs::remove_file(&path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    write_private_file(&path, contents)
}

/// The login files a run's credential writes into its home, removed when this
/// goes out of scope — after the hand-back, and on every error path too. A
/// run's home goes with the run, but a Lumi or probe home outlives a failed
/// removal, and a file left behind there must not sign anything else in.
pub(super) struct LoginFiles {
    home: PathBuf,
    files: Vec<String>,
}

impl LoginFiles {
    pub(super) fn new(spec: &Value, home: &Path) -> Self {
        let files = spec["credential"]["files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|file| file.get(0).and_then(Value::as_str))
            .filter(|relative| LOGIN_FILES.contains(relative))
            .map(str::to_string)
            .collect();
        LoginFiles {
            home: home.to_path_buf(),
            files,
        }
    }
}

impl Drop for LoginFiles {
    fn drop(&mut self) {
        let mut removed = true;
        for relative in &self.files {
            if let Err(error) = remove_home_file(&self.home, relative) {
                removed = false;
                tracing::warn!(file = %relative, %error, "could not remove a run's login file");
            }
        }
        // The marker outlives a failed removal, so the next host-login run
        // still knows to replace what is left.
        if removed && !self.files.is_empty() {
            let _ = std::fs::remove_file(self.home.join(CONNECTOR_MARKER));
        }
    }
}

/// Left in a home while it holds a connector's login. A host-login run that
/// finds it replaces the login files with the host's; without it the home's
/// files came from the host, and a newer one is a refresh worth keeping.
pub(super) const CONNECTOR_MARKER: &str = ".hulahoop-connector-login";

/// The only files a credential may write, relative to `HOME`.
pub(super) const LOGIN_FILES: [&str; 2] = [PI_AUTH_FILE, CLAUDE_CREDENTIALS_FILE];
/// The files a host-login run takes from the host. Pi has no host login.
pub(super) const HOST_LOGIN_FILES: [&str; 1] = [CLAUDE_CREDENTIALS_FILE];

/// A login file is a few hundred bytes; anything this big is not one.
pub(super) const LOGIN_FILE_CAP: u64 = 64 * 1024;

/// The OAuth login a harness rewrote during the run, when it differs from the
/// one the run was given. The file is read only when it is a plain file inside
/// the home: a symlink could point at a login that is not this connector's.
pub(super) fn refreshed_login(spec: &Value, home: &Path) -> Option<(Refresh, Value)> {
    let credential = spec.get("credential")?;
    let refresh: Refresh = serde_json::from_value(credential.get("refresh")?.clone()).ok()?;
    if !LOGIN_FILES.contains(&refresh.file.as_str()) {
        return None;
    }
    let written = credential["files"]
        .as_array()?
        .iter()
        .find(|file| file.get(0).and_then(Value::as_str) == Some(refresh.file.as_str()))
        .and_then(|file| file.get(1)?.as_str())
        .and_then(|contents| refresh.entry_in(contents));
    let current = refresh.entry_in(&read_home_file(home, &refresh.file).ok()?)?;
    (written.as_ref() != Some(&current)).then_some((refresh, current))
}

/// Agent runs and Lumi use the same credential boundary. A stored connector
/// wins over inherited host keys, particularly when it represents a subscription.
pub(super) fn apply_credential(
    env: &mut Vec<(String, String)>,
    spec: &Value,
    home: &Path,
) -> Result<()> {
    let host_home = std::env::var_os("HOME").map(PathBuf::from);
    apply_credential_from(env, spec, home, host_home.as_deref())
}

/// [`apply_credential`] with the host's home named, so a test can stand one in.
pub(super) fn apply_credential_from(
    env: &mut Vec<(String, String)>,
    spec: &Value,
    home: &Path,
    host_home: Option<&Path>,
) -> Result<()> {
    // Pi's login comes from the credential below or not at all.
    remove_home_file(home, PI_AUTH_FILE)?;
    if credential_supplied(spec) {
        // A chosen connector must not silently fall back to a different host
        // subscription when the CLI sees an old login in this reused home.
        for relative in LOGIN_FILES {
            remove_home_file(home, relative)?;
        }
    } else {
        // A connector's login a killed runner never removed: start from the
        // host's own files, however new the leftovers look. Without the
        // marker `seed_home` already kept the newer of host and home, which
        // keeps a refresh an earlier host-login run made.
        let leftover = home.join(CONNECTOR_MARKER).exists();
        for relative in HOST_LOGIN_FILES.iter().filter(|_| leftover) {
            remove_home_file(home, relative)?;
            let Some(source) = host_home.map(|host| host.join(relative)) else {
                continue;
            };
            if !source.is_file() {
                continue;
            }
            let contents = std::fs::read_to_string(&source)
                .with_context(|| format!("reading the host's {relative}"))?;
            write_private_file(&safe_home_path(home, relative)?, &contents)
                .with_context(|| format!("copying the host's {relative} into the run's home"))?;
        }
        if leftover {
            let _ = std::fs::remove_file(home.join(CONNECTOR_MARKER));
        }
        for key in contract::CREDENTIAL_ENV {
            if let Ok(value) = std::env::var(key) {
                env.push((key.into(), value));
            }
        }
    }
    if let Some(credential) = spec.get("credential") {
        for entry in credential["env"].as_array().into_iter().flatten() {
            if let (Some(name), Some(value)) = (
                entry.get(0).and_then(Value::as_str),
                entry.get(1).and_then(Value::as_str),
            ) {
                env.push((name.to_string(), value.to_string()));
            }
        }
        for entry in credential["files"].as_array().into_iter().flatten() {
            if let (Some(relative), Some(contents)) = (
                entry.get(0).and_then(Value::as_str),
                entry.get(1).and_then(Value::as_str),
            ) {
                if !LOGIN_FILES.contains(&relative) {
                    bail!("invalid credential destination");
                }
                let path = safe_home_path(home, relative)?;
                write_private_file(&path, contents)
                    .with_context(|| format!("writing {relative} into the run's home"))?;
                let marker = home.join(CONNECTOR_MARKER);
                if !marker.exists() {
                    write_private_file(&marker, "")
                        .context("marking the run's home as holding a connector's login")?;
                }
            }
        }
    }
    Ok(())
}

/// A CLI-writable home can contain symlinks left by an earlier run. Keep host
/// credentials under the canonical scratch root and reject symlinked parents.
pub(super) fn safe_home_path(home: &Path, relative: &str) -> Result<PathBuf> {
    let path = checked_home_path(home, relative, true)?.context("credential path has no parent")?;
    if std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.file_type().is_symlink()) {
        bail!("symlink in credential path");
    }
    Ok(path)
}

/// `relative` under `home` when every directory on the way is a real directory
/// (no symlink) inside the canonical home. A missing directory is created when
/// `create` is set, and otherwise means there is nothing there: `None`. The
/// last component is not checked; each caller decides what a symlink there
/// means.
pub(super) fn checked_home_path(
    home: &Path,
    relative: &str,
    create: bool,
) -> Result<Option<PathBuf>> {
    let root = home.canonicalize()?;
    let parts: Vec<_> = Path::new(relative).components().collect();
    if parts.is_empty()
        || parts
            .iter()
            .any(|part| !matches!(part, std::path::Component::Normal(_)))
    {
        bail!("invalid home path");
    }
    let mut directory = home.to_path_buf();
    for part in &parts[..parts.len() - 1] {
        directory.push(part);
        match std::fs::symlink_metadata(&directory) {
            Ok(meta) if meta.file_type().is_symlink() => bail!("symlink in credential path"),
            Ok(meta) if !meta.is_dir() => bail!("credential path is not a directory"),
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if !create {
                    return Ok(None);
                }
                std::fs::create_dir(&directory)?;
            }
            Err(error) => return Err(error.into()),
        }
    }
    if !directory.canonicalize()?.starts_with(&root) {
        bail!("credential path left scratch home");
    }
    Ok(Some(home.join(relative)))
}

/// Remove a login file from a home without following a symlink on the way:
/// a symlinked `.pi` must not lead the removal to the host's own login. A
/// symlink in the file's own place is removed as the link it is.
pub(super) fn remove_home_file(home: &Path, relative: &str) -> Result<()> {
    let Some(path) = checked_home_path(home, relative, false)? else {
        return Ok(());
    };
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// A login file the harness may have rewritten, read only when it is a plain
/// file inside the home reached through no symlink, and at most
/// [`LOGIN_FILE_CAP`] bytes: the agent controls this directory.
pub(super) fn read_home_file(home: &Path, relative: &str) -> Result<String> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let path = checked_home_path(home, relative, false)?.context("no such login file")?;
    let file = std::fs::OpenOptions::new()
        // Non-blocking too, so a FIFO planted in the file's place cannot
        // stall the runner; a regular file reads the same either way.
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
        .open(&path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > LOGIN_FILE_CAP {
        bail!("not a login file");
    }
    let mut contents = String::new();
    file.take(LOGIN_FILE_CAP + 1)
        .read_to_string(&mut contents)?;
    if contents.len() as u64 > LOGIN_FILE_CAP {
        bail!("login file too large");
    }
    Ok(contents)
}

/// A credentials file the CLI will read. Owner-only and created exclusively,
/// so a stale hardlink or symlink cannot redirect a host login into the checkout.
pub(crate) fn write_private_file(path: &Path, contents: &str) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(nix::libc::O_NOFOLLOW)
        .mode(0o600)
        .open(path)?;
    file.write_all(contents.as_bytes())?;
    Ok(())
}

/// What a harness may keep in its home under `.pi/agent`: a connector's login
/// for the run and Pi's model catalogue. Settings, packages, extensions, skills, prompts and MCP
/// configuration are the user's own setup and stay on the host.
pub(super) const PI_HOME_KEEPS: [&str; 2] = ["auth.json", "models-store.json"];

/// What a harness may keep under `.claude`: the login. Claude Code recreates
/// its runtime state; settings, hooks, plugins, skills, agents, commands and
/// `CLAUDE.md` stay on the host.
pub(super) const CLAUDE_HOME_KEEPS: [&str; 1] = [".credentials.json"];

/// Refresh the host login in a scratch home before each invocation. Both CLIs
/// store credentials under `$HOME`, and subscriptions can rotate their tokens.
/// Everything else a harness would read from its home is cleared, so a run
/// sees only what Hulahoop hands it, never the user's extensions or skills.
pub(super) fn seed_home(home: &Path) {
    let real_home = std::env::var_os("HOME").map(PathBuf::from);
    seed_home_from(home, real_home.as_deref());
}

/// [`seed_home`] with the host's home named, so a test can stand one in.
pub(super) fn seed_home_from(home: &Path, real_home: Option<&Path>) {
    let pi_dst = home.join(".pi/agent");
    let claude_dst = home.join(".claude");
    keep_only(home, &pi_dst, &PI_HOME_KEEPS);
    keep_only(home, &claude_dst, &CLAUDE_HOME_KEEPS);
    // Claude Code keeps MCP servers and project trust in `~/.claude.json`.
    for stray in [".claude.json", ".claude.json.backup"] {
        if let Ok(path) = safe_home_path(home, stray) {
            let _ = std::fs::remove_file(path);
        }
    }
    let Some(real_home) = real_home else {
        return;
    };
    // Only the catalogue: the host's own `auth.json` never reaches a run.
    let pi_src = real_home.join(".pi/agent/models-store.json");
    if pi_src.exists() && std::fs::create_dir_all(&pi_dst).is_ok() {
        refresh_login(&pi_src, &pi_dst.join("models-store.json"), home);
    }
    // `nix-direnv` lives in the user's direnv config; without it the agent's fresh
    // home re-evaluates every flake and hammers the GitHub API instead of reusing the
    // cached dev shell.
    let direnv_src = real_home.join(".config/direnv");
    let direnv_dst = home.join(".config/direnv");
    if direnv_src.exists() && !direnv_dst.exists() {
        let _ = std::process::Command::new("cp")
            .arg("-r")
            .arg(&direnv_src)
            .arg(&direnv_dst)
            .output();
    }
    let claude_src = real_home.join(".claude");
    if claude_src.exists() {
        let _ = std::fs::create_dir_all(&claude_dst);
        for name in CLAUDE_HOME_KEEPS {
            refresh_login(&claude_src.join(name), &claude_dst.join(name), home);
        }
    } else {
        let _ = std::fs::remove_file(claude_dst.join(".credentials.json"));
    }
}

/// Remove everything in `dir` but the named entries. A symlinked `dir` (an
/// agent can plant one in its own home) is removed as a link, never followed.
pub(super) fn keep_only(home: &Path, dir: &Path, keep: &[&str]) {
    let Ok(relative) = dir.strip_prefix(home) else {
        return;
    };
    let Some(relative) = relative.to_str() else {
        return;
    };
    // Walk down from the home: the first link found is removed as a link (its
    // parents are real directories by then), and nothing below it is touched.
    let mut walked = home.to_path_buf();
    for part in Path::new(relative).components() {
        walked.push(part);
        match std::fs::symlink_metadata(&walked) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let _ = std::fs::remove_file(&walked);
                return;
            }
            Ok(meta) if meta.is_dir() => {}
            _ => return,
        }
    }
    let Ok(entries) = std::fs::read_dir(&walked) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if keep.iter().any(|kept| name == std::ffi::OsStr::new(kept)) {
            continue;
        }
        let path = entry.path();
        let removed = match entry.file_type() {
            Ok(kind) if kind.is_dir() => std::fs::remove_dir_all(&path),
            _ => std::fs::remove_file(&path),
        };
        if let Err(error) = removed {
            tracing::warn!(path = %path.display(), %error, "could not clear a harness home entry");
        }
    }
}

pub(super) fn refresh_login(source: &Path, destination: &Path, home: &Path) {
    let Ok(relative) = destination.strip_prefix(home) else {
        return;
    };
    let Some(relative) = relative.to_str() else {
        return;
    };
    let Ok(path) = safe_home_path(home, relative) else {
        return;
    };
    if !source.exists() {
        let _ = std::fs::remove_file(path);
        return;
    }
    let host_newer = match (std::fs::metadata(source), std::fs::metadata(&path)) {
        (Ok(host), Ok(scratch)) => host.modified().ok() >= scratch.modified().ok(),
        _ => true,
    };
    if !host_newer {
        return;
    }
    if let Ok(contents) = std::fs::read_to_string(source) {
        if path.exists() && std::fs::remove_file(&path).is_err() {
            return;
        }
        let _ = write_private_file(&path, &contents);
    }
}

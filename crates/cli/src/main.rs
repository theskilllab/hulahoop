//! One binary, several jobs: `hulahoop up` runs the server and the runner,
//! `serve` and `runner` run one of them, and `seed`/`doctor` set a repo up and
//! check the machine. The server and runner are still separate *processes* —
//! `up` re-execs this same executable — because a crashed agent must not take the
//! server with it, and each run is killed by process group.

use anyhow::{bail, Context, Result};
use hulahoop_core::contract;
use hulahoop_runner::tools;
use hulahoop_server::{db, user_cmd};
use restart::{PidFile, Running};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Child;
use std::process::Command;
use std::sync::Once;
use std::thread;
use std::time::{Duration, Instant};
use std::{env, fs, future, path};
use tokio::signal::unix;
use tokio::signal::unix::SignalKind;
use tokio::{signal, time};

mod bundled;
mod install;
mod parent;
mod prerequisites;
mod requirements;
mod restart;
mod update;

#[tokio::main]
async fn main() -> Result<()> {
    bundled::put_tools_first();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let args: Vec<String> = env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("serve") => {
            parent::exit_with_parent();
            hulahoop_server::serve(args[1..].to_vec()).await
        }
        Some("runner") => {
            parent::exit_with_parent();
            hulahoop_runner::run(args[1..].to_vec()).await
        }
        Some("user") => user_cmd::run(args[1..].to_vec()).await,
        Some("up") => up(&args[1..]).await,
        Some("doctor") => doctor().await,
        Some("seed") => seed(&args[1..]).await,
        Some("install") => install::run(&args[1..]),
        Some("update") => update::run(&args[1..]).await,
        Some("help") | Some("--help") | Some("-h") | None => {
            println!(
                "hulahoop — the acceptance loop that keeps coding agents honest\n\
                 \n\
                 usage:\n  \
                 hulahoop up [--listen ADDR] [--port N] [--data-dir DIR]   server and runner\n  \
                 \x20                [--registration closed|invite|open]      (or HULAHOOP_REGISTRATION)\n  \
                 \x20                [--agent-sandbox on|off]                 (or HULAHOOP_AGENT_SANDBOX)\n  \
                 hulahoop serve [--data-dir DIR] [--port N]                just the server\n  \
                 hulahoop user create --owner --name N --email E           first owner, headless\n  \
                 hulahoop user setup-link                                  a fresh setup link\n  \
                 hulahoop runner [--server URL]                            just the runner\n  \
                 \x20                (token: HULAHOOP_TOKEN; --token T shows in ps)\n  \
                 hulahoop seed --repo URL|PATH [--name NAME]               register a repo\n  \
                 hulahoop doctor                                           check this machine\n  \
                 hulahoop install [--listen ADDR] [--port N] [--refresh-path]  a service (Linux)\n  \
                 \x20                [--install-packages] [--sandbox narrow|wide]  answer ahead\n  \
                 \x20                [--prerequisites-by-hand]                change nothing it needs\n  \
                 hulahoop update                                           install the latest release\n  \
                 hulahoop update --check                                   show the installed and the latest\n  \
                 hulahoop update --wait                                    wait for the work in flight first"
            );
            Ok(())
        }
        Some(other) => bail!("unknown command {other}; try `hulahoop help`"),
    }
}

/// The host that does the work runs two processes: the server owns the state, and
/// the runner owns the mirrors, the checkouts, and the agents. `up` starts both,
/// waits for the server's connection file, points the runner at it, and shuts the
/// other one down when either exits.
#[expect(
    clippy::too_many_lines,
    reason = "longer than the limit when it was set; split it"
)]
async fn up(args: &[String]) -> Result<()> {
    restart::watch()?;
    let started = restart::Started::now(args)?;
    let mut data_dir: Option<PathBuf> = None;
    let mut listen: Option<String> = None;
    let mut port: Option<String> = None;
    let mut registration: Option<String> = None;
    let mut agent_sandbox: Option<String> = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--data-dir" => {
                index += 1;
                data_dir = Some(PathBuf::from(
                    args.get(index).context("--data-dir needs a path")?,
                ));
            }
            "--listen" => {
                index += 1;
                listen = Some(
                    args.get(index)
                        .context("--listen needs an address")?
                        .clone(),
                );
            }
            "--port" => {
                index += 1;
                port = Some(args.get(index).context("--port needs a number")?.clone());
            }
            "--registration" => {
                index += 1;
                registration = Some(
                    args.get(index)
                        .context("--registration needs closed, invite or open")?
                        .clone(),
                );
            }
            "--agent-sandbox" => {
                index += 1;
                agent_sandbox = Some(
                    args.get(index)
                        .context("--agent-sandbox needs on or off")?
                        .clone(),
                );
            }
            other => bail!("unknown argument {other}"),
        }
        index += 1;
    }

    let data_dir = match data_dir {
        Some(dir) => dir,
        None => platform_data_dir()?,
    };
    fs::create_dir_all(&data_dir)?;

    let mut server_args: Vec<String> = vec!["--data-dir".into(), data_dir.display().to_string()];
    if let Some(listen) = &listen {
        server_args.push("--listen".into());
        server_args.push(listen.clone());
    }
    if let Some(port) = &port {
        server_args.push("--port".into());
        server_args.push(port.clone());
    }

    if let Some(registration) = &registration {
        server_args.push("--registration".into());
        server_args.push(registration.clone());
    }

    if let Some(agent_sandbox) = &agent_sandbox {
        server_args.push("--agent-sandbox".into());
        server_args.push(agent_sandbox.clone());
    }

    let connection_path = data_dir.join("connection.json");

    // One data directory holds exactly one connection file, so it can hold exactly one
    // live server: a second one would overwrite the file the first one's clients are
    // using, and the token with it.
    if let Some((url, pid, running_port)) = already_running(&connection_path) {
        let wanted = port
            .as_deref()
            .and_then(|text| text.parse::<i64>().ok())
            .unwrap_or(running_port);
        if wanted == running_port {
            tracing::info!(
                "a server is already up on this data directory; nothing to do url={url} pid={pid} \
                 (stop it with `kill {pid}`)"
            );
            return Ok(());
        }
        bail!(
            "a server is already up on this data directory at {url} (pid {pid}, port {running_port}), \
             and the data directory holds one connection file. Stop it with `kill {pid}` first, \
             use that server, or pick another --data-dir."
        );
    }

    // Anything left here is stale, and a stale file reads like a live server.
    let _ = fs::remove_file(&connection_path);

    let mut server = spawn(&["serve"], &server_args, &[])?;

    let deadline = Instant::now() + Duration::from_secs(30);
    let connection = loop {
        if let Ok(bytes) = fs::read(&connection_path) {
            if let Ok(value) = serde_json::from_slice::<Value>(&bytes) {
                break value;
            }
        }
        if let Some(status) = server.try_wait()? {
            bail!("the server exited with {status} before it was ready");
        }
        if Instant::now() > deadline {
            let _ = server.kill();
            bail!(
                "the server did not write {} within 30s",
                connection_path.display()
            );
        }
        thread::sleep(Duration::from_millis(100));
    };

    let pid_file = PidFile::write(&data_dir)?;
    let url = connection["url"]
        .as_str()
        .map(|url| url.to_string())
        .unwrap_or_else(|| format!("http://127.0.0.1:{}", connection["port"]));
    let token = connection["token"].as_str().unwrap_or_default().to_string();
    let mut runner = spawn(
        &["runner"],
        &runner_args(&data_dir, &url),
        &[("HULAHOOP_TOKEN", token.as_str())],
    )?;
    tracing::info!(
        server = %url,
        data_dir = %data_dir.display(),
        token_file = %connection_path.display(),
        "server and runner are up; the desktop needs the token in that file (jq -r .token …)"
    );

    // Ctrl-C in `just dev` reaches this process only, so the children have to be
    // stopped here. Otherwise the server keeps the port and the next `just dev`
    // fails with "Address already in use".
    loop {
        if let Some(status) = runner.try_wait()? {
            let _ = server.kill();
            let _ = server.wait();
            let _ = fs::remove_file(&connection_path);
            if !status.success() {
                bail!("the runner exited with {status}");
            }
            return Ok(());
        }
        if let Some(status) = server.try_wait()? {
            let _ = runner.kill();
            let _ = runner.wait();
            let _ = fs::remove_file(&connection_path);
            bail!("the server exited with {status}");
        }
        if interrupted() {
            let _ = runner.kill();
            let _ = server.kill();
            let _ = runner.wait();
            let _ = server.wait();
            // The server removes this itself on its own Ctrl-C; a SIGKILL leaves it
            // behind, and a stale file tells the next reader the wrong token.
            let _ = fs::remove_file(&connection_path);
            tracing::info!("stopped");
            return Ok(());
        }
        if restart::asked() {
            let running = Running {
                server: &mut server,
                runner: &mut runner,
                connection: &connection_path,
                pid_file,
            };
            return Err(restart::again(&started, running));
        }
        time::sleep(Duration::from_millis(500)).await;
    }
}

/// Ctrl-C or SIGTERM, watched once in the background: `timeout`, `kill`, and a
/// closed terminal all send the second one.
fn interrupted() -> bool {
    use std::sync::atomic::{AtomicBool, Ordering};
    static FLAG: AtomicBool = AtomicBool::new(false);
    static ONCE: Once = Once::new();

    ONCE.call_once(|| {
        tokio::spawn(async {
            #[cfg(unix)]
            {
                let mut term = unix::signal(SignalKind::terminate()).ok();
                tokio::select! {
                    _ = signal::ctrl_c() => {}
                    _ = async {
                        match term.as_mut() {
                            Some(stream) => {
                                stream.recv().await;
                            }
                            None => future::pending::<()>().await,
                        }
                    } => {}
                }
            }
            #[cfg(not(unix))]
            {
                let _ = tokio::signal::ctrl_c().await;
            }
            FLAG.store(true, Ordering::SeqCst);
        });
    });

    FLAG.load(Ordering::SeqCst)
}

/// The arguments `up` gives its runner. The token is not one of them: it goes
/// in `HULAHOOP_TOKEN`, because arguments show in `ps`.
fn runner_args(data_dir: &path::Path, url: &str) -> Vec<String> {
    vec![
        "--data-dir".to_string(),
        data_dir.display().to_string(),
        "--server".to_string(),
        url.to_string(),
    ]
}

/// Starts another instance of this executable, so `up` needs no second binary.
/// `envs` is for secrets: unlike arguments, `ps` does not show them.
fn spawn(command: &[&str], args: &[String], envs: &[(&str, &str)]) -> Result<Child> {
    let exe = env::current_exe().context("locating this executable")?;
    Command::new(&exe)
        .args(command)
        .args(args)
        .envs(envs.iter().copied())
        .spawn()
        .with_context(|| format!("starting {}", command.join(" ")))
}

/// The url and pid of a server that is still alive on this data directory, if the
/// connection file names one and the requested port matches.
fn already_running(path: &path::Path) -> Option<(String, i64, i64)> {
    let bytes = fs::read(path).ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    let pid = value.get("pid")?.as_i64()?;
    let port = value.get("port")?.as_i64()?;
    let alive = Command::new("kill")
        .args(["-0", &pid.to_string()])
        .status()
        .map(|status| status.success())
        .unwrap_or(false);
    if !alive {
        return None;
    }
    let url = value.get("url")?.as_str()?.to_string();
    Some((url, pid, port))
}

fn platform_data_dir() -> Result<PathBuf> {
    if let Some(dir) = env::var_os("HULAHOOP_DATA") {
        return Ok(PathBuf::from(dir));
    }
    if let Some(home) = env::var_os("HOME") {
        let home = PathBuf::from(home);
        if cfg!(target_os = "macos") {
            return Ok(home.join("Library/Application Support/hulahoop"));
        }
        if let Some(xdg) = env::var_os("XDG_DATA_HOME") {
            return Ok(PathBuf::from(xdg).join("hulahoop"));
        }
        return Ok(home.join(".local/share/hulahoop"));
    }
    bail!("cannot locate a data directory; pass --data-dir or set HULAHOOP_DATA")
}

async fn doctor() -> Result<()> {
    let probes = requirements::probes(&platform_data_dir()?).await?;
    let report = requirements::report(&probes);
    let tools_ok = report_tools(&platform_data_dir()?, &report.installed);
    let schema = report_schema().await?;
    if !(report.ok && tools_ok) {
        bail!("some prerequisites are missing");
    }
    schema?;
    println!("\nall prerequisites present");
    Ok(())
}

/// Prints whether a run of each installed harness reaches Hulahoop's tools,
/// by making the harness itself connect to the running server's endpoint.
/// No server running is a skip, not a failure. False when a harness failed.
fn report_tools(data_dir: &path::Path, installed: &[&str]) -> bool {
    let connection = contract::connection_file(data_dir);
    let live = already_running(&connection).and_then(|(url, _, _)| {
        let value: Value = serde_json::from_slice(&fs::read(&connection).ok()?).ok()?;
        Some((url, value.get("token")?.as_str()?.to_string()))
    });
    let Some((url, token)) = live else {
        println!(
            "skip  tools    no server is running on {}; start one with hulahoop up, then run doctor again",
            data_dir.display()
        );
        return true;
    };
    let endpoint = format!("{}/mcp", url.trim_end_matches('/'));
    let mut ok = true;
    for (name, adapter) in [
        ("pi", hulahoop_core::Adapter::Pi),
        ("claude", hulahoop_core::Adapter::ClaudeCode),
    ] {
        if !installed.contains(&name) {
            continue;
        }
        match tools::probe(adapter, &endpoint, &token) {
            Ok(text) => println!("ok    tools    {name}: {text}"),
            Err(reason) => {
                ok = false;
                println!("fail  tools    {name}: {reason}");
            }
        }
    }
    ok
}

/// Prints the schema line. A database from a newer binary is a failure, returned
/// rather than raised so the prerequisite verdict still prints first.
async fn report_schema() -> Result<Result<()>> {
    let data_dir = platform_data_dir()?;
    let Some(schema) = db::schema_version(&data_dir).await? else {
        println!("ok    schema   no database yet");
        return Ok(Ok(()));
    };
    let newest_applied = schema.newest_applied.unwrap_or_else(|| "none".into());
    if schema.ahead {
        println!(
            "fail  schema   {} migrations applied, newest {newest_applied}; this binary knows up to {}",
            schema.applied, schema.newest_known
        );
        return Ok(Err(anyhow::anyhow!(
            "the data directory holds a migration this binary does not have: \
             {} applied, newest {newest_applied}, but this binary's newest is {}",
            schema.applied,
            schema.newest_known
        )));
    }
    if schema.waiting > 0 {
        println!(
            "ok    schema   {} migrations applied, {} waiting; newest migration known is {}",
            schema.applied, schema.waiting, schema.newest_known
        );
        return Ok(Ok(()));
    }
    println!(
        "ok    schema   {} migrations applied; newest migration known is {}",
        schema.applied, schema.newest_known
    );
    Ok(Ok(()))
}

#[expect(
    clippy::too_many_lines,
    reason = "longer than the limit when it was set; split it"
)]
async fn seed(args: &[String]) -> Result<()> {
    let mut repo = None;
    let mut name = None;
    let mut data_dir = env::var_os("HULAHOOP_DATA")
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share/hulahoop"))
        })
        .context("cannot locate the data directory; set HULAHOOP_DATA")?;

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--repo" => {
                index += 1;
                repo = args.get(index).cloned();
            }
            "--name" => {
                index += 1;
                name = args.get(index).cloned();
            }
            "--data-dir" => {
                index += 1;
                data_dir = args
                    .get(index)
                    .map(PathBuf::from)
                    .context("--data-dir needs a path")?;
            }
            // A bare argument is the repo, so `hulahoop seed ~/src/thing` works.
            other if !other.starts_with('-') && repo.is_none() => {
                repo = Some(other.to_string());
            }
            other => bail!("unknown argument {other}"),
        }
        index += 1;
    }

    let repo = clone_source(&repo.context("--repo is required")?)?;
    let name = name.unwrap_or_else(|| {
        repo.trim_end_matches('/')
            .rsplit(['/', ':'])
            .next()
            .map(|n| n.trim_end_matches(".git").to_string())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "project".into())
    });

    let connection_path = contract::connection_file(&data_dir);
    let connection: Value =
        serde_json::from_slice(&fs::read(&connection_path).with_context(|| {
            format!(
                "read {} — is the server running?",
                connection_path.display()
            )
        })?)?;
    let port = connection["port"]
        .as_u64()
        .context("connection.json has no port")?;
    let token = connection["token"]
        .as_str()
        .context("connection.json has no token")?
        .to_string();
    let http = reqwest::Client::new();

    let gql = |query: String| {
        let http = http.clone();
        let token = token.clone();
        async move {
            let response = http
                .post(format!("http://127.0.0.1:{port}/graphql"))
                .bearer_auth(token)
                .json(&json!({ "query": query }))
                .send()
                .await?;
            let value: Value = response.json().await?;
            if let Some(errors) = value.get("errors") {
                anyhow::bail!("{errors}");
            }
            Ok::<Value, anyhow::Error>(value)
        }
    };

    // Local mode has one workspace; the seed reuses it.
    let workspaces = gql("{ workspaces { id name } }".into()).await?;
    let workspace_id = workspaces["data"]["workspaces"][0]["id"]
        .as_str()
        .context("no workspace yet — start the app once so it seeds local mode")?
        .to_string();

    let project = gql(format!(
        "mutation {{ createProject(workspaceId: \"{workspace_id}\", name: \"{name}\") {{ id }} }}"
    ))
    .await?;
    let project_id = project["data"]["createProject"]["id"]
        .as_str()
        .context("createProject returned no id")?
        .to_string();

    let repo_json = gql(format!(
        "mutation {{ addRepo(projectId: \"{project_id}\", name: \"{name}\", remoteUrl: {}) {{ id vcs contractVersion }} }}",
        serde_json::to_string(&repo)?
    ))
    .await?;
    let repo_id = repo_json["data"]["addRepo"]["id"]
        .as_str()
        .context("addRepo returned no id")?
        .to_string();
    println!(
        "project {project_id} with repo {repo_id} ({})",
        repo_json["data"]["addRepo"]["vcs"].as_str().unwrap_or("?")
    );

    // Two pi agents and one claude agent. The names are what WORKFLOWS.md asks
    // for (`@Test Author`), and the document is the only thing that decides who
    // works a status.
    let mut agent_ids = Vec::new();
    for (agent_name, adapter, model) in [
        ("Test Author", "pi", "anthropic/claude-sonnet-4-5"),
        ("Implementer", "pi", "anthropic/claude-opus-4-5"),
        ("Reviewer", "claude_code", "sonnet"),
    ] {
        let created = gql(format!(
            "mutation {{ createAgent(workspaceId: \"{workspace_id}\", name: \"{agent_name}\", adapter: \"{adapter}\", model: \"{model}\") {{ id }} }}"
        ))
        .await?;
        let agent_id = created["data"]["createAgent"]["id"]
            .as_str()
            .context("createAgent returned no id")?
            .to_string();
        agent_ids.push(agent_id);
    }

    println!("agents created: {}", agent_ids.len());
    println!("cloned from: {repo}\nnext: create an issue in the app, or open it and press Start");
    Ok(())
}

/// What the server clones a seeded repository from. Hulahoop never works in the
/// given directory: a local repository is named by its absolute path, which
/// `jj git clone` takes like any url, and anything else is used as the url.
fn clone_source(repo: &str) -> Result<String> {
    let local = PathBuf::from(repo);
    if local.exists() {
        let absolute = local
            .canonicalize()
            .with_context(|| format!("reading the repository path {repo}"))?;
        return Ok(absolute.to_string_lossy().to_string());
    }
    if repo.contains("://") || repo.contains('@') {
        return Ok(repo.to_string());
    }
    bail!("{repo} is neither a local repository nor a url to clone from")
}

#[cfg(test)]
mod secret_tests {
    use super::*;
    use std::path::Path;

    /// `up` starts its runner with these arguments; the token goes in the
    /// environment, never here, where `ps` would show it.
    #[test]
    fn the_runner_started_by_up_gets_no_token_argument() {
        let args = runner_args(Path::new("/data"), "http://127.0.0.1:1234");
        assert!(!args.iter().any(|arg| arg.contains("token")), "{args:?}");
        let at = args.iter().position(|arg| arg == "--server").unwrap();
        assert_eq!(args[at + 1], "http://127.0.0.1:1234");
    }

    #[test]
    fn the_end_to_end_loop_hands_its_runner_the_token_by_environment() {
        let script = include_str!("../../../tests/e2e/loop.sh");
        let line = script
            .lines()
            .find(|line| line.contains("hulahoop\" runner"))
            .expect("loop.sh starts a runner");
        assert!(!line.contains("--token"), "{line}");
        assert!(line.contains("--server"), "still the remote way: {line}");
        assert!(
            script.contains("HULAHOOP_TOKEN="),
            "token goes by environment"
        );
    }
}

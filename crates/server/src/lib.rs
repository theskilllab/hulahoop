//! Hulahoop server: GraphQL for the desktop, an internal HTTP API for the
//! runner, and the single writer for the SQLite database.

pub mod api;
pub mod auth;
pub mod branches;
pub mod capacity;
pub mod changes;
pub mod checklists;
pub mod connectors;
pub mod cost;
pub mod db;
pub mod decision;
pub mod decisions;
pub mod effort;
pub mod engine;
pub mod event_archive;
mod failures;
mod finish;
pub mod github;
pub mod gql;
pub mod lumi;
pub mod mcp;
pub mod mentions;
pub mod model;
pub mod models;
mod moments;
pub mod parents;
pub mod proposals;
pub mod pulls;
mod push;
pub mod rank;
pub mod release_drafts;
pub mod release_notes;
pub mod repo_choice;
pub mod resume;
pub mod routines;
pub mod run_log;
pub mod services;
pub mod signin;
pub mod skills;
pub mod split_proposals;
pub mod splits;
pub mod stuck;
pub mod sub_tasks;
pub mod tasks;
pub mod tenancy;
pub mod transcript;
pub mod user_cmd;
pub mod vault;
pub mod waits;
pub mod workflows;

use crate::services::{SettingService, SkillService, WorkspaceService};
use anyhow::Context;
use axum::extract::{Request, State, WebSocketUpgrade};
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing;
use hulahoop_core::contract;
use std::io;
use std::io::ErrorKind;
use std::net::SocketAddr;
use std::net::{IpAddr, UdpSocket};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use std::{env, fs};
use std::{path, process};
use tokio::fs::remove_file;
use tokio::net::TcpListener;
use tokio::{signal, time};
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;

/// `on` (the default) or `off`; anything else is an error.
fn parse_agent_sandbox(value: Option<&str>) -> anyhow::Result<bool> {
    match value {
        None | Some("on") => Ok(true),
        Some("off") => Ok(false),
        Some(other) => anyhow::bail!("the agent sandbox is `on` or `off`, not `{other}`"),
    }
}

/// Runs the server until Ctrl-C. The caller owns the runtime and log filter,
/// so `hulahoop serve` and any test can start this without a second main.
#[expect(
    clippy::too_many_lines,
    reason = "longer than the limit when it was set; split it"
)]
pub async fn serve(args: Vec<String>) -> anyhow::Result<()> {
    let mut data_dir = env::var_os("HULAHOOP_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(default_data_dir);
    let mut port: u16 = 0;
    let mut listen: IpAddr = IpAddr::from([127, 0, 0, 1]);
    let mut print_connection = false;
    let mut registration = env::var("HULAHOOP_REGISTRATION").ok();
    let mut agent_sandbox = env::var("HULAHOOP_AGENT_SANDBOX").ok();
    let mut push_relay: Option<String> = None;

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--data-dir" => {
                index += 1;
                data_dir = PathBuf::from(args.get(index).context("--data-dir needs a path")?);
            }
            "--port" => {
                index += 1;
                port = args
                    .get(index)
                    .context("--port needs a number")?
                    .parse()
                    .context("--port must be a number")?;
            }
            "--listen" => {
                index += 1;
                listen = args
                    .get(index)
                    .context("--listen needs an address")?
                    .parse()
                    .context("--listen takes an IP address; 127.0.0.1 keeps it loopback-only")?;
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
            "--push-relay" => {
                index += 1;
                push_relay = Some(
                    args.get(index)
                        .context("--push-relay needs an address")?
                        .clone(),
                );
            }
            "--print-connection" => print_connection = true,
            other => anyhow::bail!("unknown argument {other}"),
        }
        index += 1;
    }

    // A relative `--data-dir` is what a person types, and it is resolved against this
    // process's working directory. Every path handed to a runner is resolved against
    // *that* process's working directory — a checkout, elsewhere entirely — where the
    // same relative string points at nothing. Six hours went into a run that could not
    // find its own credentials for exactly this reason, so the data dir is absolute
    // from here on.
    fs::create_dir_all(&data_dir).context("creating the data directory")?;
    data_dir =
        fs::canonicalize(&data_dir).with_context(|| format!("resolving {}", data_dir.display()))?;

    // Refuse a typo before anything starts: a sandbox that silently stayed off
    // is worse than a server that did not start.
    let agent_sandbox = parse_agent_sandbox(agent_sandbox.as_deref())
        .context("--agent-sandbox / HULAHOOP_AGENT_SANDBOX")?;

    let database = db::Db::open(&data_dir).await?;
    let workspace_id = database.seed_local().await?;
    tracing::info!(%workspace_id, data_dir = %data_dir.display(), "server starting");
    // A server stopped mid sign-in can leave a login on disk; none is live now.
    signin::sweep(&data_dir);

    // The token lives with the data, so restarting the server — a rebuild, a crash, a
    // laptop that woke up — does not sign every client out of its own workspace.
    let mut engine = engine::Engine::new(database);
    engine.agent_sandbox = agent_sandbox;
    if let Some(address) = push_relay {
        engine.push_relay = address.trim_end_matches('/').to_string();
    }
    if !agent_sandbox {
        tracing::warn!("the agent sandbox is OFF: agents run with the runner's own file access");
    }
    let engine = Arc::new(engine);
    // A workspace gets its starter house rules and release notes rules once; startup is the one place
    // that sees every workspace, including ones made before the rules existed.
    for workspace in WorkspaceService::new(&engine.db).list().await? {
        let id = workspace.id;
        let skills = SkillService::new(&engine.db);
        skills.seed_house_rules(id, None).await?;
        skills.seed_release_notes(id).await?;
    }
    // Nothing fetches at startup, so a repository fetched before onboarding
    // existed gets its onboarding task here, once.
    if let Err(error) = engine.onboard_fetched().await {
        tracing::warn!("onboarding the repositories fetched before: {error:#}");
    }
    let token = match stored_token(&engine).await? {
        Some(token) => token,
        None => {
            let token = random_token();
            remember_token(&engine, &token).await?;
            token
        }
    };

    if let Some(mode) = registration {
        auth::set_registration(&engine.db, &mode)
            .await
            .context("--registration / HULAHOOP_REGISTRATION")?;
    }

    let api_state = Arc::new(api::ApiState {
        engine: engine.clone(),
        token: token.clone(),
        runner_id_default: format!("runner-{}", process::id()),
    });

    let app = router(api_state);

    let socket = SocketAddr::from((listen, port));
    let listener = TcpListener::bind(socket).await.map_err(|cause| {
        if cause.kind() == ErrorKind::AddrInUse {
            anyhow::anyhow!(
                "{socket} is already taken, so this server cannot start. \
                 Something else is listening there — a Hulahoop server from an earlier run \
                 answers `pgrep -ax hulahoop` and can be stopped with `kill <pid>`. \
                 Pass a different --port, or use the server that is already up: its token \
                 is in {}/connection.json.",
                data_dir.display()
            )
        } else {
            anyhow::Error::new(cause).context(format!("binding {socket}"))
        }
    })?;
    let address = listener.local_addr()?;

    let connection_path = contract::connection_file(&data_dir);
    let connection = serde_json::json!({
        "listen": listen.to_string(),
        "port": address.port(),
        "url": format!("http://{}:{}", advertise_host(listen), address.port()),
        "token": token,
        "pid": process::id(),
        "data_dir": data_dir.display().to_string(),
    });
    fs::write(&connection_path, serde_json::to_vec_pretty(&connection)?)?;
    restrict_permissions(&connection_path)?;
    if print_connection {
        println!("{}", serde_json::to_string(&connection)?);
    }
    tracing::info!(
        listen = %listen,
        port = address.port(),
        url = %format!("http://{}:{}", advertise_host(listen), address.port()),
        "listening"
    );

    if !listen.is_loopback() {
        tracing::warn!(
            "listening on {listen}, which is not loopback: put Hulahoop behind HTTPS, \
             because passwords and tokens travel in clear text over plain HTTP"
        );
    }
    announce_setup(&engine, &connection).await?;
    // Runs created from here on end only through the tools; see
    // `Engine::legacy_marker_run`.
    engine.record_marker_cutover().await?;
    // A parent's status is derived from its sub-tasks; parents that predate
    // the rule, or that a crash left behind, are put right at every start.
    engine.follow_all_parents().await?;

    // A runner that dies leaves runs `running`; the reaper is the only place
    // that can tell a dead run from a slow one.
    let reaper = engine.clone();
    tokio::spawn(async move {
        let mut ticker = time::interval(Duration::from_secs(5));
        loop {
            ticker.tick().await;
            if let Err(error) = reaper.reap_dead_runs().await {
                tracing::warn!(%error, "reaping runs failed");
            }
            if let Err(error) = auth::purge_expired_sessions(&reaper.db).await {
                tracing::warn!("purging expired sessions: {error:#}");
            }
            if let Err(error) = reaper.reap_lumi_jobs().await {
                tracing::warn!(%error, "reaping Lumi jobs failed");
            }
        }
    });

    // Pull requests are read from a cache this keeps in step with GitHub.
    tokio::spawn(engine.clone().pull_sync_loop());
    // After a merge, the other pull requests are asked again until GitHub
    // has worked out whether they conflict.
    tokio::spawn(engine.clone().conflict_check_loop());

    // Turns a task is owed but never got, such as one a restart cut off, start
    // here instead of waiting for somebody to touch the task.
    tokio::spawn(engine.clone().resume_loop());

    // Ended runs' events move out of the database into their folders.
    tokio::spawn(engine.clone().event_archive_loop());

    // Routines fire on this clock; nothing else looks at their times.
    tokio::spawn(engine.clone().routine_loop());

    // Devices hear of their workspace's Inbox from what the change feed says moved.
    tokio::spawn(engine.clone().push_loop());

    // Tasks left Done with a merged pull request and no merge recorded are
    // repaired once; start does not wait on GitHub for it.
    let repairer = engine.clone();
    tokio::spawn(async move {
        if let Err(error) = repairer.repair_missed_merges().await {
            tracing::warn!("repairing missed merges failed: {error:#}");
        }
    });

    let connection_path_clone = connection_path.clone();
    let shutdown = async move {
        let _ = signal::ctrl_c().await;
        let _ = remove_file(&connection_path_clone).await;
        tracing::info!("server stopped");
    };

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown)
        .await
        .context("serving HTTP")?;
    Ok(())
}

/// While nobody has a password, logs a fresh single-use setup link. `hulahoop up`
/// shows the server's log, so the link appears there too.
async fn announce_setup(
    engine: &engine::Engine,
    connection: &serde_json::Value,
) -> anyhow::Result<()> {
    if !auth::needs_setup(&engine.db).await? {
        return Ok(());
    }
    let token = auth::issue_setup_token(&engine.db).await?;
    let url = connection["url"].as_str().unwrap_or_default();
    tracing::info!(
        "first run: open {url}/setup?token={token} to create the owner (valid 30 minutes, one use)"
    );
    Ok(())
}

/// The browser origins allowed to call the server: the desktop's Tauri origin
/// and Vite's fixed dev port.
pub(crate) const DESKTOP_ORIGINS: [&str; 5] = [
    "tauri://localhost",
    "http://tauri.localhost",
    "https://tauri.localhost",
    "http://localhost:5183",
    "http://127.0.0.1:5183",
];

/// Every route the server answers. `serve` binds it; tests drive it directly.
pub fn router(api_state: Arc<api::ApiState>) -> axum::Router {
    let schema = gql::build_schema(api_state.engine.clone());
    let ws_schema = schema.clone();
    let authenticator = Arc::new(auth::Authenticator::new(
        api_state.engine.clone(),
        api_state.token.clone(),
    ));
    let ws_auth = authenticator.clone();
    let graphql = axum::Router::new()
        .route("/graphql", routing::post(graphql_handler))
        .layer(middleware::from_fn_with_state(authenticator, graphql_auth))
        .with_state(schema);
    axum::Router::new()
        .merge(graphql)
        .route(
            "/graphql/ws",
            routing::get(move |headers: HeaderMap, upgrade: WebSocketUpgrade| {
                gql::serve_websocket(ws_schema.clone(), ws_auth.clone(), headers, upgrade)
            }),
        )
        .route("/health", routing::get(|| async { "ok" }))
        .merge(auth::router(api_state.clone()))
        .merge(mcp::router(api_state.clone()))
        .merge(api::router(api_state))
        // The desktop runs from the Tauri origin (or Vite's fixed dev port).
        // Multi-user deployment also requires identity-aware GraphQL authorization.
        // An arbitrary website must not read workspace reports or mutate budgets
        // through the local GraphQL endpoint.
        .layer(
            CorsLayer::new()
                .allow_origin(DESKTOP_ORIGINS.map(HeaderValue::from_static))
                .allow_methods([Method::GET, Method::POST])
                .allow_headers([CONTENT_TYPE, AUTHORIZATION]),
        )
        .layer(TraceLayer::new_for_http())
}

/// GraphQL over HTTP carries a bearer token like the WebSocket's `connection_init`:
/// the server token (the local owner), a session or a personal API token. Without
/// one, any page in the browser could post a `text/plain` "simple request" here and
/// act on the workspace — CORS only stops it reading the answer. The user it
/// resolves to travels to the resolvers as request data.
async fn graphql_auth(
    State(authenticator): State<Arc<auth::Authenticator>>,
    mut request: Request,
    next: Next,
) -> Response {
    let user = authenticator
        .resolve(auth::bearer(request.headers()))
        .await
        .ok()
        .flatten();
    match user {
        Some(user) => {
            request.extensions_mut().insert(user);
            next.run(request).await
        }
        None => IntoResponse::into_response(StatusCode::UNAUTHORIZED),
    }
}

async fn graphql_handler(
    State(schema): State<gql::HulahoopSchema>,
    axum::Extension(user): axum::Extension<auth::CurrentUser>,
    request: async_graphql_axum::GraphQLRequest,
) -> async_graphql_axum::GraphQLResponse {
    schema.execute(request.into_inner().data(user)).await.into()
}

/// The host a client should dial: loopback when the server listens everywhere,
/// otherwise the address it was told to bind. A runner on the same machine reads
/// this file, and the desktop only uses the same value for its local mode.
/// The address to put in `connection.json`, and so the one a remote desktop pastes
/// into its connect screen. Binding `0.0.0.0` accepts every interface; advertising
/// `0.0.0.0` or `127.0.0.1` would send a Mac on the LAN to itself.
fn advertise_host(listen: IpAddr) -> IpAddr {
    if listen.is_unspecified() {
        primary_ip().unwrap_or_else(|| IpAddr::from([127, 0, 0, 1]))
    } else {
        listen
    }
}

/// The address this machine reaches the default route with. A UDP socket sends no
/// packets here; `connect` only resolves which local address the kernel would use.
fn primary_ip() -> Option<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    socket.local_addr().ok().map(|addr| addr.ip())
}

pub(crate) fn default_data_dir() -> PathBuf {
    if let Some(dir) = dirs_data_dir() {
        return dir.join("hulahoop");
    }
    PathBuf::from(".hulahoop-data")
}

fn dirs_data_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        env::var_os("HOME").map(|home| PathBuf::from(home).join("Library/Application Support"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
    }
}

async fn stored_token(engine: &engine::Engine) -> anyhow::Result<Option<String>> {
    Ok(SettingService::new(&engine.db)
        .get("token")
        .await?
        .filter(|value| !value.is_empty()))
}

async fn remember_token(engine: &engine::Engine, token: &str) -> anyhow::Result<()> {
    SettingService::new(&engine.db).set("token", token).await
}

fn random_token() -> String {
    use rand::RngCore;
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

fn restrict_permissions(path: &path::Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(path)?.permissions();
        permissions.set_mode(0o600);
        fs::set_permissions(path, permissions)?;
    }
    Ok(())
}

#[cfg(test)]
mod agent_sandbox_switch_tests {
    use super::parse_agent_sandbox;

    #[test]
    fn it_is_on_unless_told_off() {
        assert!(parse_agent_sandbox(None).unwrap());
        assert!(parse_agent_sandbox(Some("on")).unwrap());
        assert!(!parse_agent_sandbox(Some("off")).unwrap());
    }

    #[test]
    fn a_bad_value_refuses_to_start() {
        let error = parse_agent_sandbox(Some("of")).unwrap_err().to_string();
        assert!(error.contains("`of`"), "{error}");
    }
}

#[cfg(test)]
mod auth_tests {
    //! Both ways into GraphQL — HTTP and the WebSocket — want the server token.

    use super::*;
    use async_graphql::http::{WebSocketProtocols, WsMessage};
    use futures::stream;
    use futures::StreamExt;
    use serde_json::json;
    use std::path::PathBuf;
    use std::time::Duration;
    use std::{env, fs};
    use tokio::net::TcpListener;
    use tokio::time;

    const TOKEN: &str = "the-server-token";

    async fn engine() -> (Arc<engine::Engine>, PathBuf) {
        let directory = env::temp_dir().join(format!("hulahoop-auth-{}", uuid::Uuid::now_v7()));
        let database = db::Db::open(&directory).await.unwrap();
        database.seed_local().await.unwrap();
        (Arc::new(engine::Engine::new(database)), directory)
    }

    #[tokio::test]
    async fn graphql_over_http_needs_the_token() {
        let (engine, directory) = engine().await;
        let app = router(Arc::new(api::ApiState {
            engine,
            token: TOKEN.to_string(),
            runner_id_default: "runner-test".to_string(),
        }));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let http = reqwest::Client::new();
        let url = format!("http://{address}/graphql");
        let query = json!({ "query": "{ workspaces { id } }" });

        let none = http.post(&url).json(&query).send().await.unwrap();
        assert_eq!(none.status(), reqwest::StatusCode::UNAUTHORIZED);
        let wrong = http
            .post(&url)
            .bearer_auth("not-the-token")
            .json(&query)
            .send()
            .await
            .unwrap();
        assert_eq!(wrong.status(), reqwest::StatusCode::UNAUTHORIZED);
        // A cross-site "simple request" gets nowhere either.
        let simple = http
            .post(&url)
            .header("content-type", "text/plain")
            .body(query.to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(simple.status(), reqwest::StatusCode::UNAUTHORIZED);

        let right = http
            .post(&url)
            .bearer_auth(TOKEN)
            .json(&query)
            .send()
            .await
            .unwrap();
        assert_eq!(right.status(), reqwest::StatusCode::OK);
        let body: serde_json::Value = right.json().await.unwrap();
        assert!(body.get("errors").is_none(), "{body}");
        assert!(body["data"]["workspaces"].is_array(), "{body}");

        // Health stays open, so a launcher can wait for the server.
        let health = http
            .get(format!("http://{address}/health"))
            .send()
            .await
            .unwrap();
        assert_eq!(health.status(), reqwest::StatusCode::OK);
        let _ = fs::remove_dir_all(&directory);
    }

    /// The frames a socket answers to `input`, until it closes or goes quiet.
    async fn answers(input: Vec<serde_json::Value>, init_timeout: Duration) -> Vec<WsMessage> {
        let (engine, directory) = engine().await;
        let schema = gql::build_schema(engine.clone());
        let frames: Vec<String> = input.iter().map(|frame| frame.to_string()).collect();
        // The client keeps the socket open after its frames, as a real one would.
        let input = stream::iter(frames).chain(stream::pending()).boxed();
        let output = gql::socket_messages(
            schema,
            Arc::new(auth::Authenticator::new(engine, TOKEN.to_string())),
            input,
            WebSocketProtocols::GraphQLWS,
            init_timeout,
        );
        futures::pin_mut!(output);
        let mut seen = Vec::new();
        while let Ok(Some(message)) = time::timeout(Duration::from_secs(1), output.next()).await {
            seen.push(message);
        }
        let _ = fs::remove_dir_all(&directory);
        seen
    }

    fn closed_with(messages: &[WsMessage]) -> Option<(u16, String)> {
        messages.iter().find_map(|message| match message {
            WsMessage::Close(code, reason) => Some((*code, reason.clone())),
            WsMessage::Text(_) => None,
        })
    }

    #[tokio::test]
    async fn a_socket_with_the_wrong_token_is_closed_as_forbidden() {
        let seen = answers(
            vec![json!({ "type": "connection_init", "payload": { "token": "nope" } })],
            Duration::from_secs(10),
        )
        .await;
        assert_eq!(
            closed_with(&seen),
            Some((gql::CLOSE_FORBIDDEN, gql::BAD_TOKEN.to_string()))
        );
    }

    #[tokio::test]
    async fn a_subscription_before_connection_init_closes_the_socket() {
        let seen = answers(
            vec![json!({
                "type": "subscribe", "id": "1",
                "payload": { "query": "subscription { runDiff(runId: \"00000000-0000-0000-0000-000000000000\") { patch } }" }
            })],
            Duration::from_secs(10),
        )
        .await;
        let (code, _) = closed_with(&seen).expect("the socket is closed");
        assert_eq!(code, 1011);
        assert!(
            seen.iter()
                .all(|m| !matches!(m, WsMessage::Text(text) if text.contains("\"next\""))),
            "{seen:?}"
        );
    }

    #[tokio::test]
    async fn a_socket_that_never_initialises_is_closed() {
        let seen = answers(Vec::new(), Duration::from_millis(100)).await;
        assert_eq!(
            closed_with(&seen).map(|(code, _)| code),
            Some(gql::CLOSE_INIT_TIMEOUT)
        );
    }

    #[tokio::test]
    async fn the_right_token_is_acknowledged_and_the_timeout_stops() {
        let seen = answers(
            vec![json!({ "type": "connection_init", "payload": { "token": TOKEN } })],
            Duration::from_millis(200),
        )
        .await;
        assert!(
            matches!(&seen[0], WsMessage::Text(text) if text.contains("connection_ack")),
            "{seen:?}"
        );
        assert_eq!(closed_with(&seen), None, "an initialised socket stays open");
    }
}

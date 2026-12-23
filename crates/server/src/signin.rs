//! OAuth sign-in for the subscription connectors, through Pi's own login.
//!
//! `pi auth login <provider> --no-browser` already knows each provider's OAuth
//! flow: it prints a link (and, for a device flow, a code), waits for the person,
//! and writes the login into `~/.pi/agent/auth.json`. It insists on a terminal,
//! so the server gives it a pseudo-terminal, points `HOME` at a fresh scratch
//! directory so the host's own login is never read or touched, relays the link
//! and the code to the Connectors screen, and seals the entry Pi wrote.
//!
//! The pseudo-terminal comes from `pty-process`: it spawns onto a pty with
//! tokio's process API on Linux and macOS, and adds little beyond `rustix`,
//! which the workspace already builds.

use crate::connectors;
use crate::connectors::KIND_SUBSCRIPTION;
use crate::engine::Engine;
use anyhow::{anyhow, bail, Context as _, Result};
use async_graphql::{SimpleObject, ID};
use hulahoop_core::credential;
use hulahoop_core::credential::PI_AUTH_FILE;
use std::collections::HashMap;
use std::env;
use std::ffi::OsString;
use std::fs;
use std::fs::{DirBuilder, Permissions};
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use std::{result, str};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Child;
use tokio::sync::Mutex as AsyncMutex;
use tokio::sync::{mpsc, watch};
use tokio::{sync, time};
use uuid::Uuid;

/// How long a sign-in may wait for the person before it is stopped.
pub const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// How long a finished sign-in stays readable, so a screen polling it sees the end.
const KEEP_FINISHED: Duration = Duration::from_secs(10 * 60);
/// How long a GraphQL call waits for the next thing worth showing.
const ANSWER_WITHIN: Duration = Duration::from_secs(15);
/// Output kept from Pi: the most recent this many bytes, enough for a link, a
/// code and a closing error however long a spinner ran before them.
const OUTPUT_LIMIT: usize = 64 * 1024;
/// An escape sequence or character still arriving is held back at most this
/// long before it is decoded as it stands.
const PENDING_LIMIT: usize = 4096;

/// The host settings Pi needs to reach a provider from behind a proxy or a
/// private certificate authority, and to print in the host's language. None
/// of them is a secret; everything else in the server's environment stays out.
const PASS_THROUGH_ENV: [&str; 10] = [
    "HTTPS_PROXY",
    "HTTP_PROXY",
    "NO_PROXY",
    "https_proxy",
    "http_proxy",
    "no_proxy",
    "NODE_EXTRA_CA_CERTS",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "LANG",
];

/// The [`PASS_THROUGH_ENV`] variables the server has, for a Pi it starts.
pub(crate) fn pass_through_env() -> Vec<(&'static str, OsString)> {
    PASS_THROUGH_ENV
        .into_iter()
        .filter_map(|name| env::var_os(name).map(|value| (name, value)))
        .collect()
}

/// One sign-in as the Connectors screen sees it. The tokens never appear here.
#[derive(Debug, Clone, SimpleObject)]
pub struct SignIn {
    pub id: ID,
    pub connector_id: String,
    /// `starting`, `waiting`, `done`, `failed` or `cancelled`.
    pub state: String,
    /// The page the person opens to sign in.
    pub url: Option<String>,
    /// The code a device flow asks the person to enter on that page.
    pub user_code: Option<String>,
    /// Whether the provider shows a code the person pastes back here.
    pub needs_code: bool,
    pub error: Option<String>,
}

impl SignIn {
    fn is_finished(&self) -> bool {
        matches!(self.state.as_str(), "done" | "failed" | "cancelled")
    }

    fn is_showable(&self) -> bool {
        self.is_finished() || self.url.is_some() || self.user_code.is_some()
    }
}

enum Control {
    Code(String),
    Cancel,
}

struct Session {
    connector_id: &'static str,
    /// Set the moment the sign-in is cancelled or replaced, so a login that
    /// finishes at the same instant is not stored anyway.
    cancelled: AtomicBool,
    view: watch::Sender<SignIn>,
    control: mpsc::UnboundedSender<Control>,
    /// Pi's output so far. The view changes only under this lock, so a code
    /// being passed and a prompt being read never cross.
    output: Mutex<Output>,
}

/// The sign-ins in progress and recently finished, by id. Held in memory: a
/// sign-in does not survive a server restart, and the person starts another.
pub struct Registry {
    sessions: Mutex<Sessions>,
    /// Held while a finished sign-in checks it is still the connector's
    /// current one and stores its login, so an older sign-in can never write
    /// over a newer one.
    store: sync::Mutex<()>,
    /// How long a sign-in may wait; a field so a test need not wait ten minutes.
    pub timeout: Duration,
}

#[derive(Default)]
struct Sessions {
    by_id: HashMap<Uuid, Arc<Session>>,
    /// The newest sign-in of each connector: the only one whose login is kept.
    current: HashMap<&'static str, Uuid>,
}

impl Default for Registry {
    fn default() -> Self {
        Self {
            sessions: Mutex::default(),
            store: AsyncMutex::default(),
            timeout: SIGN_IN_TIMEOUT,
        }
    }
}

impl Registry {
    fn get(&self, id: Uuid) -> Option<Arc<Session>> {
        self.sessions.lock().ok()?.by_id.get(&id).cloned()
    }

    /// Make a sign-in its connector's current one, cancelling the one before
    /// it, in one step: two starts at once cannot both stay live.
    fn begin(&self, id: Uuid, session: Arc<Session>) {
        let Ok(mut sessions) = self.sessions.lock() else {
            return;
        };
        if let Some(previous) = sessions
            .current
            .insert(session.connector_id, id)
            .and_then(|previous| sessions.by_id.get(&previous).cloned())
        {
            previous.cancel();
        }
        sessions.by_id.insert(id, session);
    }

    fn is_current(&self, connector_id: &str, id: Uuid) -> bool {
        self.sessions
            .lock()
            .is_ok_and(|sessions| sessions.current.get(connector_id) == Some(&id))
    }

    fn remove(&self, id: Uuid) {
        if let Ok(mut sessions) = self.sessions.lock() {
            if let Some(session) = sessions.by_id.remove(&id) {
                if sessions.current.get(session.connector_id) == Some(&id) {
                    sessions.current.remove(session.connector_id);
                }
            }
        }
    }
}

impl Session {
    /// Stop this sign-in. `false` when it had already ended.
    fn cancel(&self) -> bool {
        self.cancelled.store(true, Ordering::SeqCst);
        !self.view.borrow().is_finished() && self.control.send(Control::Cancel).is_ok()
    }
}

/// The Pi provider a connector signs in to, for the entries that sign in.
fn provider_for(connector_id: &str) -> Result<(&'static str, &'static str)> {
    let entry = connectors::entry(connector_id)
        .ok_or_else(|| anyhow!("unknown connector `{connector_id}`"))?;
    match entry.pi_provider {
        Some(provider) if entry.kind == KIND_SUBSCRIPTION => Ok((entry.id, provider)),
        _ => bail!("`{}` connects with a key, not a sign-in", entry.name),
    }
}

fn parse_id(id: &ID) -> Result<Uuid> {
    Uuid::parse_str(id.as_str()).map_err(|_| anyhow!("unknown sign-in `{}`", id.as_str()))
}

/// Start a sign-in and answer once there is a link or a code to show, or the
/// login already ended.
pub async fn start(engine: &Arc<Engine>, connector_id: &str) -> Result<SignIn> {
    let (connector_id, provider) = provider_for(connector_id)?;
    let id = Uuid::now_v7();
    let home = scratch_home(&engine.db.data_dir, id)?;
    let spawned = spawn_login(&engine.pi_bin, provider, &home);
    let (child, pty) = match spawned {
        Ok(spawned) => spawned,
        Err(error) => {
            let _ = fs::remove_dir_all(&home);
            return Err(error);
        }
    };
    let (view, mut watcher) = watch::channel(SignIn {
        id: ID(id.to_string()),
        connector_id: connector_id.to_string(),
        state: "starting".into(),
        url: None,
        user_code: None,
        needs_code: false,
        error: None,
    });
    let (control, controls) = mpsc::unbounded_channel();
    let session = Arc::new(Session {
        connector_id,
        cancelled: AtomicBool::new(false),
        view,
        control,
        output: Mutex::default(),
    });
    engine.signins.begin(id, session.clone());
    tokio::spawn(drive(
        engine.clone(),
        id,
        session,
        Login {
            provider,
            home,
            child,
            pty,
        },
        controls,
    ));
    let _ = time::timeout(ANSWER_WITHIN, watcher.wait_for(SignIn::is_showable)).await;
    let view = watcher.borrow().clone();
    Ok(view)
}

/// A sign-in as it stands, for the screen's poll.
pub fn status(engine: &Engine, id: &ID) -> Result<Option<SignIn>> {
    let id = parse_id(id)?;
    Ok(engine
        .signins
        .get(id)
        .map(|session| session.view.borrow().clone()))
}

/// Pass the code the provider showed to Pi, then answer once the login ends or
/// asks again, within a bounded wait.
pub async fn submit_code(engine: &Engine, id: &ID, code: &str) -> Result<SignIn> {
    let session = engine
        .signins
        .get(parse_id(id)?)
        .ok_or_else(|| anyhow!("that sign-in has ended; start a new one"))?;
    let code = code.trim();
    if code.is_empty() || code.contains(['\r', '\n']) {
        bail!("paste the code the provider showed, on one line");
    }
    if session.view.borrow().is_finished() {
        bail!("that sign-in has ended; start a new one");
    }
    let mut watcher = session.view.subscribe();
    if let Ok(mut output) = session.output.lock() {
        output.submitted(code);
        session.view.send_modify(|view| view.needs_code = false);
    }
    session
        .control
        .send(Control::Code(code.to_string()))
        .map_err(|_| anyhow!("that sign-in has ended; start a new one"))?;
    let _ = time::timeout(
        ANSWER_WITHIN,
        watcher.wait_for(|view| view.is_finished() || view.needs_code),
    )
    .await;
    let view = watcher.borrow().clone();
    Ok(view)
}

/// Stop a sign-in. `false` when there is nothing left to stop.
pub fn cancel(engine: &Engine, id: &ID) -> Result<bool> {
    let Some(session) = engine.signins.get(parse_id(id)?) else {
        return Ok(false);
    };
    Ok(session.cancel())
}

/// A private, empty home for one login: Pi writes the login here and nowhere
/// else, and the directory goes when the sign-in ends.
fn scratch_home(data_dir: &Path, id: Uuid) -> Result<PathBuf> {
    private_dir(&signin_root(data_dir)?, &id.to_string())
}

/// A private, empty home for one use of Pi with a login in it (a central
/// refresh), beside the sign-in homes so the start-up sweep covers it too.
pub(crate) fn private_home(data_dir: &Path, purpose: &str) -> Result<PathBuf> {
    private_dir(
        &signin_root(data_dir)?,
        &format!("{purpose}-{}", Uuid::now_v7()),
    )
}

/// `DATA_DIR/signin`, owner-only from the moment it exists.
fn signin_root(data_dir: &Path) -> Result<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let root = data_dir.join("signin");
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&root)?;
    fs::set_permissions(&root, Permissions::from_mode(0o700))?;
    Ok(root)
}

/// A new directory created owner-only, never widened and narrowed after.
fn private_dir(root: &Path, name: &str) -> Result<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    let home = root.join(name);
    DirBuilder::new().mode(0o700).create(&home)?;
    Ok(home)
}

/// Remove every sign-in and refresh home a stopped server left behind: one
/// killed between Pi writing a login and the cleanup would otherwise keep live
/// tokens on disk. Run at start-up, before any sign-in can begin.
pub fn sweep(data_dir: &Path) {
    let Ok(entries) = fs::read_dir(data_dir.join("signin")) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let removed = match entry.file_type() {
            Ok(kind) if kind.is_dir() => fs::remove_dir_all(&path),
            _ => fs::remove_file(&path),
        };
        if let Err(error) = removed {
            tracing::warn!(path = %path.display(), %error, "could not remove a leftover sign-in home");
        }
    }
}

struct Login {
    provider: &'static str,
    home: PathBuf,
    child: Child,
    pty: pty_process::Pty,
}

fn spawn_login(pi: &Path, provider: &str, home: &Path) -> Result<(Child, pty_process::Pty)> {
    let (pty, pts) = pty_process::open().context("could not open a terminal for the sign-in")?;
    // Wide enough that Pi never wraps the sign-in link across lines.
    pty.resize(pty_process::Size::new(50, 2000))?;
    let child = pty_process::Command::new(pi)
        .args(["auth", "login", provider, "--no-browser"])
        .env_clear()
        .env("HOME", home)
        .env("PATH", env::var_os("PATH").unwrap_or_default())
        .env("NO_COLOR", "1")
        .env("TERM", "dumb")
        .envs(pass_through_env())
        .current_dir(home)
        .kill_on_drop(true)
        .spawn(pts)
        .with_context(|| format!("could not start `{}`", pi.display()))?;
    Ok((child, pty))
}

/// Everything after the start: relay Pi's output, pass the code, stop on
/// cancel or timeout, and seal the login when Pi writes one.
async fn drive(
    engine: Arc<Engine>,
    id: Uuid,
    session: Arc<Session>,
    login: Login,
    mut controls: mpsc::UnboundedReceiver<Control>,
) {
    let Login {
        provider,
        home,
        mut child,
        pty,
    } = login;
    let (mut reader, mut writer) = pty.into_split();
    let mut read_task = {
        let session = session.clone();
        tokio::spawn(async move {
            let mut chunk = [0u8; 4096];
            // A pty reports EIO once the child is gone; that is its end of file.
            while let Ok(size) = reader.read(&mut chunk).await {
                if size == 0 {
                    break;
                }
                let Ok(mut output) = session.output.lock() else {
                    break;
                };
                let parsed = output.push(&chunk[..size]);
                session.view.send_modify(|view| parsed.apply(view));
            }
        })
    };

    let deadline = time::sleep(engine.signins.timeout);
    tokio::pin!(deadline);
    let ending = loop {
        tokio::select! {
            status = child.wait() => break Ending::Exited(status.ok()),
            _ = &mut deadline => break Ending::Failed("Sign-in timed out".into()),
            control = controls.recv() => match control {
                Some(Control::Code(code)) => {
                    let line = format!("{code}\r");
                    if writer.write_all(line.as_bytes()).await.is_err() || writer.flush().await.is_err() {
                        break Ending::Failed("Pi stopped listening for the code".into());
                    }
                }
                Some(Control::Cancel) | None => break Ending::Cancelled,
            },
        }
    };
    if !matches!(ending, Ending::Exited(_)) {
        let _ = child.kill().await;
    }
    // The reader ends with the child. A grandchild still holding the terminal
    // would keep it reading, so a stuck one is stopped rather than left behind.
    if time::timeout(Duration::from_secs(2), &mut read_task)
        .await
        .is_err()
    {
        read_task.abort();
    }
    let result = match ending {
        Ending::Exited(Some(status)) if status.success() => {
            finish(&engine, id, &session, provider, &home).await
        }
        Ending::Exited(_) => {
            let message = session
                .output
                .lock()
                .map(|output| output.failure())
                .unwrap_or_default();
            Err(message)
        }
        Ending::Failed(message) => Err(message),
        Ending::Cancelled => Ok("cancelled"),
    };
    let _ = fs::remove_dir_all(&home);
    session.view.send_modify(|view| {
        view.needs_code = false;
        match result {
            Ok(state) => view.state = state.into(),
            Err(message) => {
                view.state = "failed".into();
                view.error = Some(message);
            }
        }
    });
    tokio::spawn(async move {
        time::sleep(KEEP_FINISHED).await;
        engine.signins.remove(id);
    });
}

enum Ending {
    Exited(Option<ExitStatus>),
    Failed(String),
    Cancelled,
}

/// Seal the login Pi wrote into the connector's row — unless the sign-in was
/// cancelled or a newer one for the connector started meanwhile, whose login
/// is the one the person is waiting for.
async fn finish(
    engine: &Engine,
    id: Uuid,
    session: &Session,
    provider: &str,
    home: &Path,
) -> result::Result<&'static str, String> {
    let connector_id = session.connector_id;
    let _store = engine.signins.store.lock().await;
    if session.cancelled.load(Ordering::SeqCst) || !engine.signins.is_current(connector_id, id) {
        return Ok("cancelled");
    }
    let auth = fs::read_to_string(home.join(PI_AUTH_FILE))
        .map_err(|_| "Pi finished without writing a login".to_string())?;
    let auth: serde_json::Value =
        serde_json::from_str(&auth).map_err(|_| "Pi wrote a login Hulahoop cannot read")?;
    let entry = auth
        .get(provider)
        .filter(|entry| credential::is_oauth(entry))
        .ok_or_else(|| format!("Pi finished without an OAuth login for {provider}"))?;
    let label = ["email", "accountEmail"]
        .into_iter()
        .find_map(|field| entry[field].as_str())
        .unwrap_or("signed in");
    engine
        .set_agent_oauth(connector_id, entry, label)
        .await
        .map(|_| "done")
        .map_err(|error| {
            tracing::warn!(%error, connector_id, "could not store a sign-in");
            "Hulahoop could not store the login".to_string()
        })
}

/// What Pi printed, with escape sequences removed, and what it has said so far.
#[derive(Default)]
struct Output {
    /// Bytes read but not decoded yet: a character or an escape sequence the
    /// last read cut in half, completed by the next one.
    pending: Vec<u8>,
    /// The most recent [`OUTPUT_LIMIT`] bytes of decoded text.
    text: String,
    /// Where the text stood when a code was last passed: a new prompt after it
    /// means the code was not accepted.
    code_mark: usize,
    codes: Vec<String>,
}

/// What one read taught us about the sign-in.
struct Parsed {
    url: Option<String>,
    user_code: Option<String>,
    needs_code: bool,
}

impl Parsed {
    fn apply(&self, view: &mut SignIn) {
        if view.is_finished() {
            return;
        }
        if view.url.is_none() {
            view.url = self.url.clone();
        }
        if view.user_code.is_none() {
            view.user_code = self.user_code.clone();
        }
        view.needs_code = self.needs_code;
        if view.url.is_some() || view.user_code.is_some() {
            view.state = "waiting".into();
        }
    }
}

impl Output {
    fn push(&mut self, bytes: &[u8]) -> Parsed {
        self.pending.extend_from_slice(bytes);
        let complete = decode_complete(&mut self.pending);
        self.text.push_str(&strip_ansi(&complete));
        self.keep_tail();
        Parsed {
            url: first_url(&self.text),
            user_code: user_code(&self.text),
            needs_code: self.text[self.code_mark..].contains("Paste the code"),
        }
    }

    /// Drop the oldest text past [`OUTPUT_LIMIT`]: a spinner that ran for ten
    /// minutes must not crowd out the prompt or the error that follow it.
    fn keep_tail(&mut self) {
        if self.text.len() <= OUTPUT_LIMIT {
            return;
        }
        let mut cut = self.text.len() - OUTPUT_LIMIT;
        while !self.text.is_char_boundary(cut) {
            cut += 1;
        }
        self.text.drain(..cut);
        self.code_mark = self.code_mark.saturating_sub(cut);
    }

    fn submitted(&mut self, code: &str) {
        self.code_mark = self.text.len();
        self.codes.push(code.to_string());
    }

    /// Pi's last words, cleaned of anything that could be a secret: lines that
    /// name tokens and the codes the person pasted, which the terminal echoed.
    fn failure(&self) -> String {
        let line = self
            .text
            .lines()
            .rev()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .find(|line| {
                let lower = line.to_lowercase();
                !lower.contains("access")
                    && !lower.contains("refresh")
                    && !lower.contains("token")
                    && !self.codes.iter().any(|code| line.contains(code.as_str()))
            });
        match line {
            Some(line) => line.chars().take(200).collect(),
            None => "Sign-in failed".into(),
        }
    }
}

/// The text of every complete character and escape sequence in `pending`,
/// leaving there what a later read will complete. Invalid bytes decode as
/// U+FFFD; anything held back longer than [`PENDING_LIMIT`] is decoded as is.
fn decode_complete(pending: &mut Vec<u8>) -> String {
    let mut text = String::new();
    let mut rest: &[u8] = pending;
    loop {
        match str::from_utf8(rest) {
            Ok(valid) => {
                text.push_str(valid);
                rest = &[];
                break;
            }
            Err(error) => {
                let (valid, after) = rest.split_at(error.valid_up_to());
                text.push_str(str::from_utf8(valid).unwrap_or_default());
                match error.error_len() {
                    Some(length) => {
                        text.push('\u{fffd}');
                        rest = &after[length..];
                    }
                    // A character cut off at the end of the read.
                    None => {
                        rest = after;
                        break;
                    }
                }
            }
        }
    }
    let mut held = text.split_off(incomplete_escape(&text)).into_bytes();
    held.extend_from_slice(rest);
    if held.len() > PENDING_LIMIT {
        text.push_str(&String::from_utf8_lossy(&held));
        held.clear();
    }
    *pending = held;
    text
}

/// Where an escape sequence the text ends inside of begins, or the text's
/// length when it ends on a complete one.
fn incomplete_escape(text: &str) -> usize {
    let Some(start) = text.rfind('\u{1b}') else {
        return text.len();
    };
    let mut sequence = text[start + 1..].chars();
    let complete = match sequence.next() {
        None => false,
        Some('[') => sequence.any(|c| ('@'..='~').contains(&c)),
        Some(']') => sequence.any(|c| c == '\u{7}'),
        Some(_) => true,
    };
    if complete {
        text.len()
    } else {
        start
    }
}

/// Terminal output without its escape sequences and carriage returns.
fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => match chars.next() {
                // CSI: parameters, then one final byte in @..~.
                Some('[') => {
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                // OSC: up to BEL or ESC \.
                Some(']') => {
                    while let Some(c) = chars.next() {
                        if c == '\u{7}' {
                            break;
                        }
                        if c == '\u{1b}' {
                            chars.next();
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\r' => {}
            c => out.push(c),
        }
    }
    out
}

/// The first `https://` link in the text, once whitespace after it shows it
/// is whole: a link a read cut short is not a link yet.
fn first_url(text: &str) -> Option<String> {
    let start = text.find("https://")?;
    let rest = &text[start..];
    let end = rest.find(char::is_whitespace)?;
    Some(rest[..end].trim_end_matches(['.', ',', ')']).to_string())
}

/// The code after `enter code:`, as a device flow prints it, once whitespace
/// after it shows it is whole.
fn user_code(text: &str) -> Option<String> {
    const MARK: &str = "enter code:";
    let start = text.to_ascii_lowercase().find(MARK)? + MARK.len();
    let rest = text[start..].trim_start();
    let end = rest.find(char::is_whitespace)?;
    Some(rest[..end].trim_end_matches(['.', ',']).to_string()).filter(|code| !code.is_empty())
}

#[cfg(test)]
mod tests;

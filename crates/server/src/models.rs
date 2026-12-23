//! What a harness can run.
//!
//! The catalogue belongs to the harness, not to Hulahoop. pi keeps its store at
//! `~/.pi/agent/models-store.json` — providers, model ids, names and the prices a
//! cost report needs. Reading that file means a model that pi learns about
//! appears in the app without a release, and a price that changes is read fresh
//! instead of being frozen into a constant. Which providers are offered is up to
//! the connectors: a Pi run signs in through them only.
//!
//! Claude Code keeps no such file, but it lists its models when a program
//! starts it, so that list is asked of Claude Code itself ([`claude_catalogue`]).
//! No model name is written into Hulahoop.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use crate::signin;
use async_graphql::SimpleObject;
use std::process::Stdio;
use std::{env, fs, io};
use tokio::io::BufReader;
use tokio::process::Command;
use tokio::sync::Mutex;
use tokio::time;

/// One choice in a model dropdown, with the numbers a cost estimate needs.
#[derive(Debug, Clone, SimpleObject)]
pub struct ModelOption {
    /// What to store on the agent: `provider/id` for pi, the alias for Claude.
    pub id: String,
    pub label: String,
    pub provider: String,
    /// Dollars per million input tokens, when the harness publishes one.
    pub cost_in: Option<f64>,
    pub cost_out: Option<f64>,
    pub context_window: Option<i64>,
}

fn pi_home() -> Option<PathBuf> {
    let home = env::var("HOME").ok()?;
    Some(PathBuf::from(home).join(".pi").join("agent"))
}

/// Every model a harness offers that can be read without starting it, in the
/// order its owner lists them. Claude Code's come from [`claude_catalogue`] and
/// Pi's from [`pi_catalogue`].
pub fn catalogue(harness: &str) -> Vec<ModelOption> {
    match harness {
        "fake" => vec![ModelOption {
            id: "fake".into(),
            label: "Fake (development)".into(),
            provider: "fake".into(),
            cost_in: None,
            cost_out: None,
            context_window: None,
        }],
        _ => Vec::new(),
    }
}

/// Pi's models for a model dropdown: those of the providers a connected entry
/// serves, because a run can start on no other. A provider missing from the
/// host's store comes from Pi's built-in catalogue.
pub async fn pi_catalogue(pi: &Path, connected: &[&str]) -> Vec<ModelOption> {
    if connected.is_empty() {
        return Vec::new();
    }
    let Some(home) = pi_home() else {
        return cached_catalogue_models(pi, connected).await;
    };
    let available: Vec<String> = connected
        .iter()
        .map(|provider| provider.to_string())
        .collect();
    let mut out = store_models(&home, &available);
    let missing: Vec<&str> = connected
        .iter()
        .copied()
        .filter(|provider| !out.iter().any(|model| model.provider == *provider))
        .collect();
    if !missing.is_empty() {
        out.extend(cached_catalogue_models(pi, &missing).await);
    }
    out
}

/// The models in a Pi home's `models-store.json`, for the given providers. An
/// empty provider list shows everything, which a price lookup wants.
fn store_models(home: &Path, available: &[String]) -> Vec<ModelOption> {
    let store = fs::read_to_string(home.join("models-store.json")).unwrap_or_default();
    let Ok(store) = serde_json::from_str::<serde_json::Value>(&store) else {
        return Vec::new();
    };
    let Some(providers) = store.as_object() else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for (provider, entry) in providers {
        if !available.is_empty() && !available.iter().any(|name| name == provider) {
            continue;
        }
        let Some(models) = entry.get("models").and_then(|value| value.as_array()) else {
            continue;
        };
        for model in models {
            let Some(id) = model.get("id").and_then(|value| value.as_str()) else {
                continue;
            };
            let label = model
                .get("name")
                .and_then(|value| value.as_str())
                .unwrap_or(id)
                .to_string();
            let cost = model.get("cost");
            out.push(ModelOption {
                id: format!("{provider}/{id}"),
                label,
                provider: provider.clone(),
                cost_in: cost
                    .and_then(|value| value.get("input"))
                    .and_then(|v| v.as_f64()),
                cost_out: cost
                    .and_then(|value| value.get("output"))
                    .and_then(|v| v.as_f64()),
                context_window: model.get("contextWindow").and_then(|v| v.as_i64()),
            });
        }
    }
    out
}

/// How long a listing from Pi is reused. Pi's built-in catalogue changes with
/// a Pi release, not between two opens of a model dropdown.
const CATALOGUE_TTL: Duration = Duration::from_secs(10 * 60);

type CatalogueKey = (PathBuf, Vec<String>);
type Catalogues = HashMap<CatalogueKey, (Instant, Vec<ModelOption>)>;

/// Listings by Pi binary and providers. The lock is held while Pi runs, so
/// screens asking at once share one start of Pi instead of one each.
static CATALOGUE_CACHE: LazyLock<Mutex<Catalogues>> = LazyLock::new(Default::default);

/// [`catalogue_models`], reused for [`CATALOGUE_TTL`]: starting Node and Pi
/// on every models query held each request open for seconds.
async fn cached_catalogue_models(pi: &Path, providers: &[&str]) -> Vec<ModelOption> {
    let mut wanted: Vec<String> = providers
        .iter()
        .map(|provider| provider.to_string())
        .collect();
    wanted.sort();
    wanted.dedup();
    let key = (pi.to_path_buf(), wanted);
    let mut cache = CATALOGUE_CACHE.lock().await;
    if let Some((at, models)) = cache.get(&key) {
        if at.elapsed() < CATALOGUE_TTL {
            return models.clone();
        }
    }
    let models = catalogue_models(pi, providers).await;
    cache.retain(|_, (at, _)| at.elapsed() < CATALOGUE_TTL);
    cache.insert(key, (Instant::now(), models.clone()));
    models
}

/// Pi's built-in catalogue for some providers. `pi --list-models` lists only
/// the providers it holds a login for, so it runs offline in an empty home with
/// a placeholder login per provider — the placeholders authenticate nothing and
/// the host's own login is never read. The listing has no names or prices.
async fn catalogue_models(pi: &Path, providers: &[&str]) -> Vec<ModelOption> {
    let Ok(home) = tempdir() else {
        return Vec::new();
    };
    let listed = list_models(pi, &home, providers).await;
    let _ = fs::remove_dir_all(&home);
    let output = listed.unwrap_or_default();
    parse_model_list(&output, providers)
}

fn tempdir() -> io::Result<PathBuf> {
    let home = env::temp_dir().join(format!("hulahoop-pi-models-{}", uuid::Uuid::now_v7()));
    fs::create_dir_all(home.join(".pi/agent"))?;
    Ok(home)
}

async fn list_models(pi: &Path, home: &Path, providers: &[&str]) -> Option<String> {
    let mut auth = serde_json::Map::new();
    for provider in providers {
        // Pi lists a provider's models only for the login type it accepts, and
        // Codex accepts only an OAuth login.
        let placeholder = if *provider == "openai-codex" {
            serde_json::json!({"type": "oauth", "access": "placeholder", "refresh": "placeholder", "expires": 0})
        } else {
            serde_json::json!({"type": "api_key", "key": "placeholder"})
        };
        auth.insert(provider.to_string(), placeholder);
    }
    fs::write(
        home.join(".pi/agent/auth.json"),
        serde_json::Value::Object(auth).to_string(),
    )
    .ok()?;
    let output = time::timeout(
        Duration::from_secs(20),
        Command::new(pi)
            .args(["--offline", "--list-models"])
            .env_clear()
            .env("HOME", home)
            .env("PATH", env::var_os("PATH").unwrap_or_default())
            .env("NO_COLOR", "1")
            .envs(signin::pass_through_env())
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Rows of `pi --list-models`: `provider model context max-out thinking images`.
fn parse_model_list(output: &str, providers: &[&str]) -> Vec<ModelOption> {
    output
        .lines()
        .filter_map(|line| {
            let mut columns = line.split_whitespace();
            let provider = columns.next()?;
            let id = columns.next()?;
            if !providers.contains(&provider) {
                return None;
            }
            Some(ModelOption {
                id: format!("{provider}/{id}"),
                label: id.to_string(),
                provider: provider.to_string(),
                cost_in: None,
                cost_out: None,
                context_window: columns.next().and_then(parse_size),
            })
        })
        .collect()
}

/// `200K`, `1M`, `262.1K` as a token count.
fn parse_size(size: &str) -> Option<i64> {
    let (number, scale) = match size.chars().last()? {
        'K' => (&size[..size.len() - 1], 1_000.0),
        'M' => (&size[..size.len() - 1], 1_000_000.0),
        _ => (size, 1.0),
    };
    number
        .parse::<f64>()
        .ok()
        .map(|value| (value * scale).round() as i64)
}

/// How long Claude Code's list is reused. It changes with a Claude Code
/// release or a change of plan, not between two opens of a model dropdown.
const CLAUDE_TTL: Duration = Duration::from_secs(10 * 60);

type ClaudeLists = HashMap<(PathBuf, bool), (Instant, Vec<ModelOption>)>;

/// Listings by Claude Code binary and whether a login was handed over. The
/// lock is held while Claude Code runs, so screens asking at once share one
/// start of it.
static CLAUDE_CACHE: LazyLock<Mutex<ClaudeLists>> = LazyLock::new(Default::default);

/// The models Claude Code offers, asked of Claude Code itself. `env` is the
/// login a run would get (a key or a setup token), so the list is the one that
/// account may use; without one Claude Code still lists what it ships with.
/// Empty when Claude Code cannot be started or does not answer. A listing that
/// came back empty is not kept, so the next open asks again.
pub async fn claude_catalogue(claude: &Path, env: &[(String, String)]) -> Vec<ModelOption> {
    let key = (claude.to_path_buf(), !env.is_empty());
    let mut cache = CLAUDE_CACHE.lock().await;
    if let Some((at, models)) = cache.get(&key) {
        if at.elapsed() < CLAUDE_TTL {
            return models.clone();
        }
    }
    let models = parse_claude_models(&ask_claude(claude, env).await.unwrap_or_default());
    cache.retain(|_, (at, _)| at.elapsed() < CLAUDE_TTL);
    if !models.is_empty() {
        cache.insert(key, (Instant::now(), models.clone()));
    }
    models
}

const CLAUDE_REQUEST: &str = "hulahoop-models";

/// Starts Claude Code the way an embedding program does and reads its reply to
/// the opening request, which lists its models. No prompt is sent, so no model
/// runs. It starts in an empty home: the host's own Claude files are not read,
/// and a login is only ever passed through the environment, never as a session
/// file Claude Code might refresh behind the stored one.
async fn ask_claude(claude: &Path, env: &[(String, String)]) -> Option<String> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
    let home = env::temp_dir().join(format!("hulahoop-claude-models-{}", uuid::Uuid::now_v7()));
    fs::create_dir_all(&home).ok()?;
    let reply = async {
        let mut child = Command::new(claude)
            .args([
                "-p",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--verbose",
            ])
            .current_dir(&home)
            .env_clear()
            .env("HOME", &home)
            .env("PATH", env::var_os("PATH").unwrap_or_default())
            .env("NO_COLOR", "1")
            .envs(signin::pass_through_env())
            .envs(env.iter().map(|(name, value)| (name, value)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .ok()?;
        // Stdin stays open until the reply is read: closing it ends the session.
        let mut stdin = child.stdin.take()?;
        let request = serde_json::json!({
            "type": "control_request",
            "request_id": CLAUDE_REQUEST,
            "request": {"subtype": "initialize"},
        });
        stdin
            .write_all(format!("{request}\n").as_bytes())
            .await
            .ok()?;
        stdin.flush().await.ok()?;
        let mut lines = BufReader::new(child.stdout.take()?).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if line.contains(CLAUDE_REQUEST) {
                return Some(line);
            }
        }
        None
    };
    let reply = time::timeout(Duration::from_secs(20), reply)
        .await
        .ok()
        .flatten();
    let _ = fs::remove_dir_all(&home);
    reply
}

/// The `models` of Claude Code's reply, in its order and under its own names.
/// `default` is left out: it is whichever model Claude Code picks that day, so
/// an agent set to it would change models without anybody choosing to.
fn parse_claude_models(reply: &str) -> Vec<ModelOption> {
    let Ok(reply) = serde_json::from_str::<serde_json::Value>(reply) else {
        return Vec::new();
    };
    let Some(models) = reply
        .pointer("/response/response/models")
        .and_then(|value| value.as_array())
    else {
        return Vec::new();
    };
    models
        .iter()
        .filter_map(|model| {
            let id = model.get("value")?.as_str()?;
            if id.is_empty() || id == "default" {
                return None;
            }
            let label = model
                .get("displayName")
                .and_then(|value| value.as_str())
                .filter(|name| !name.is_empty())
                .unwrap_or(id);
            Some(ModelOption {
                id: id.to_string(),
                label: label.to_string(),
                provider: "claude_code".into(),
                cost_in: None,
                cost_out: None,
                context_window: None,
            })
        })
        .collect()
}

/// A model's list prices in dollars per million tokens, as Pi's store
/// publishes them. Cached input has its own rates; a model whose provider
/// publishes none has `None` there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ListPrice {
    pub input: f64,
    pub output: f64,
    pub cache_read: Option<f64>,
    pub cache_write: Option<f64>,
}

/// The list price of `provider/id`, from the store of the Pi home this server
/// runs with, whichever providers it is signed in to.
pub fn list_price(model: &str) -> Option<ListPrice> {
    list_price_in(&pi_home()?, model)
}

fn list_price_in(home: &Path, model: &str) -> Option<ListPrice> {
    let (provider, id) = model.split_once('/')?;
    let store = fs::read_to_string(home.join("models-store.json")).ok()?;
    let store: serde_json::Value = serde_json::from_str(&store).ok()?;
    let cost = store
        .get(provider)?
        .get("models")?
        .as_array()?
        .iter()
        .find(|entry| entry.get("id").and_then(|value| value.as_str()) == Some(id))?
        .get("cost")?;
    let price = |name: &str| cost.get(name).and_then(|value| value.as_f64());
    Some(ListPrice {
        input: price("input")?,
        output: price("output")?,
        cache_read: price("cacheRead"),
        cache_write: price("cacheWrite"),
    })
}

/// Dollars per token for a model, when the catalogue publishes a price.
pub fn price_per_token(model: &str) -> Option<(f64, f64)> {
    // Only Pi's store publishes prices; a Claude Code name has no `/`.
    if !model.contains('/') {
        return None;
    }
    store_models(&pi_home()?, &[])
        .into_iter()
        .find(|entry| entry.id == model)
        .and_then(|entry| entry.cost_in.zip(entry.cost_out))
        .map(|(input, output)| (input / 1_000_000.0, output / 1_000_000.0))
}

#[cfg(test)]
mod tests;

//! Keeping a run's credentials out of what it reports.
//!
//! An agent has a shell, so `env` or `cat ~/.pi/agent/auth.json` prints the
//! keys and OAuth tokens the run was handed. Every line the runner posts — run
//! events, the transcript artifact, a Lumi reply — goes through a [`Redactor`]
//! built from the run's own credential first.

use crate::contract;
use serde_json::Value;
use std::sync::{Arc, PoisonError, RwLock};

/// What a redacted secret reads as.
const REDACTED: &str = "[redacted]";
/// Shorter values are labels (`oauth`, `api_key`), not secrets, and replacing
/// them would mangle ordinary output.
const MIN_SECRET: usize = 8;
/// A run of token characters this long inside a credential value is redacted on
/// its own too, so one segment of a JWT or a token quoted without its prefix
/// still goes.
const MIN_TOKEN_PIECE: usize = 20;

/// Clones share one set of secrets, so a token the login watcher learns
/// mid-run is redacted from the output loop's lines too.
#[derive(Debug, Default, Clone)]
pub struct Redactor {
    /// Longest first, so a secret that contains another is replaced whole.
    secrets: Arc<RwLock<Vec<String>>>,
}

impl Redactor {
    /// The secrets in a spec's credential and in the environment the agent runs
    /// with: every credential env value, every string inside a credential file,
    /// and any host key or token passed through.
    pub fn new(spec: &Value, env: &[(String, String)]) -> Self {
        let mut found = Vec::new();
        let credential = &spec["credential"];
        for entry in credential["env"].as_array().into_iter().flatten() {
            if let Some(value) = entry.get(1).and_then(Value::as_str) {
                found.push(value.to_string());
            }
        }
        for entry in credential["files"].as_array().into_iter().flatten() {
            if let Some(contents) = entry.get(1).and_then(Value::as_str) {
                match serde_json::from_str::<Value>(contents) {
                    Ok(file) => strings_in(&file, &mut found),
                    Err(_) => found.push(contents.to_string()),
                }
            }
        }
        for (name, value) in env {
            let host_secret = contract::CREDENTIAL_ENV.contains(&name.as_str())
                && (name.contains("KEY") || name.contains("TOKEN"));
            if host_secret
                || name == "GITHUB_TOKEN"
                || name == "GH_TOKEN"
                || name == "HULAHOOP_MCP_TOKEN"
            {
                found.push(value.clone());
            }
        }
        Self::from_values(found)
    }

    fn from_values(values: Vec<String>) -> Self {
        let redactor = Redactor::default();
        redactor.add(values);
        redactor
    }

    /// Redact every string in `value` from now on: a sign-in a harness
    /// refreshed mid-run, which the spec could not name.
    pub fn learn(&self, value: &Value) {
        let mut found = Vec::new();
        strings_in(value, &mut found);
        self.add(found);
    }

    fn add(&self, values: Vec<String>) {
        let mut secrets = self.secrets.write().unwrap_or_else(PoisonError::into_inner);
        for value in values {
            let value = value.trim();
            if value.len() >= MIN_SECRET {
                secrets.push(value.to_string());
            }
            secrets.extend(
                value
                    .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
                    .filter(|piece| piece.len() >= MIN_TOKEN_PIECE)
                    .map(str::to_string),
            );
        }
        secrets.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        secrets.dedup();
    }

    /// The line with every known secret replaced.
    pub fn redact(&self, line: &str) -> String {
        let mut line = line.to_string();
        let secrets = self.secrets.read().unwrap_or_else(PoisonError::into_inner);
        for secret in secrets.iter() {
            if line.contains(secret.as_str()) {
                line = line.replace(secret.as_str(), REDACTED);
            }
        }
        line
    }
}

fn strings_in(value: &Value, found: &mut Vec<String>) {
    match value {
        Value::String(text) => found.push(text.clone()),
        Value::Array(items) => items.iter().for_each(|item| strings_in(item, found)),
        Value::Object(map) => map.values().for_each(|item| strings_in(item, found)),
        _ => {}
    }
}

#[cfg(test)]
mod tests;

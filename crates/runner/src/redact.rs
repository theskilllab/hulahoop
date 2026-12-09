//! Keeping a run's credentials out of what it reports.
//!
//! An agent has a shell, so `env` or `cat ~/.pi/agent/auth.json` prints the
//! keys and OAuth tokens the run was handed. Every line the runner posts — run
//! events, the transcript artifact, a Lumi reply — goes through a [`Redactor`]
//! built from the run's own credential first.

use hulahoop_core::contract;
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
mod tests {
    use super::*;
    use serde_json::json;

    /// The MCP run token is the one credential a sandboxed run holds; it never
    /// reaches a transcript line.
    #[test]
    fn the_mcp_run_token_is_redacted() {
        let token = "hrt_0192f0c8a1b27c3d9e4f5a6b7c8d9e0f_3f7a9c2e1b0d4f6a8c9e2b1d0f3a5c7e9b2d4f6a8c0e1f3a5b7c9d2e4f6a8b0c";
        let env = vec![
            (
                "HULAHOOP_MCP_URL".to_string(),
                "http://127.0.0.1:4000/mcp".to_string(),
            ),
            ("HULAHOOP_MCP_TOKEN".to_string(), token.to_string()),
        ];
        let redactor = Redactor::new(&json!({}), &env);
        let clean = redactor.redact(&format!("curl -H 'Authorization: Bearer {token}'"));
        assert!(!clean.contains(token), "the run token leaked: {clean}");
        assert!(!clean.contains("3f7a9c2e1b0d4f6a8c9e2b1d0f3a5c7e"));
    }

    #[test]
    fn credential_env_and_file_values_are_redacted() {
        let file = json!({"anthropic": {
            "type": "oauth",
            "access": "sk-ant-oat01-ACCESSTOKENVALUE0123456789",
            "refresh": "sk-ant-ort01-REFRESHTOKENVALUE0123456789",
            "expires": 1_700_000_000_000_i64,
            "email": "person@example.com",
        }});
        let spec = json!({ "credential": {
            "env": [["OPENCODE_KEY", "ocg-secret-key-value"]],
            "files": [[".pi/agent/auth.json", file.to_string()]],
        }});
        let env = vec![
            ("PATH".to_string(), "/usr/bin:/bin".to_string()),
            (
                "ANTHROPIC_API_KEY".to_string(),
                "sk-ant-api03-hostkey".to_string(),
            ),
            (
                "ANTHROPIC_BASE_URL".to_string(),
                "https://api.example.com".to_string(),
            ),
        ];
        let redactor = Redactor::new(&spec, &env);

        let line = format!(
            "{{\"type\":\"tool_result\",\"content\":\"{}\"}}",
            file.to_string().replace('"', "\\\"")
        );
        let clean = redactor.redact(&line);
        for secret in [
            "ACCESSTOKENVALUE",
            "REFRESHTOKENVALUE",
            "person@example.com",
        ] {
            assert!(!clean.contains(secret), "a credential value leaked");
        }
        assert!(clean.contains("oauth"), "labels stay readable");
        assert!(clean.contains("1700000000000"), "numbers stay");

        let env_line = "OPENCODE_KEY=ocg-secret-key-value ANTHROPIC_API_KEY=sk-ant-api03-hostkey";
        let clean = redactor.redact(env_line);
        assert!(!clean.contains("ocg-secret-key-value"));
        assert!(!clean.contains("sk-ant-api03-hostkey"));
        assert!(redactor
            .redact("base https://api.example.com")
            .contains("https://api.example.com"));
    }

    #[test]
    fn a_token_piece_is_redacted_on_its_own() {
        let spec = json!({ "credential": {
            "env": [["ANTHROPIC_OAUTH_TOKEN", "prefix.AAAAAAAAAAAAAAAAAAAAAAAAAAAA.suffix"]],
            "files": [],
        }});
        let redactor = Redactor::new(&spec, &[]);
        assert_eq!(
            redactor.redact("payload AAAAAAAAAAAAAAAAAAAAAAAAAAAA here"),
            "payload [redacted] here"
        );
        assert_eq!(redactor.redact("nothing secret"), "nothing secret");
    }

    #[test]
    fn a_gh_token_is_redacted_like_a_github_token() {
        let env = vec![(
            "GH_TOKEN".to_string(),
            "ghs_installationtoken123".to_string(),
        )];
        let redactor = Redactor::new(&json!({}), &env);
        assert!(!redactor
            .redact("calling with ghs_installationtoken123 now")
            .contains("ghs_installationtoken123"));
    }
}

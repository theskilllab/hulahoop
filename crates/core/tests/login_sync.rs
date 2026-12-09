//! What the server and the runner agree on to carry a refreshed sign-in from
//! one run to the others: the descriptor's version, writing an entry back
//! into a login file, and the harness's own expired-session ending.

use hulahoop_core::credential::{
    session_expired, Refresh, CLAUDE_CREDENTIALS_FILE, FORMAT_CLAUDE, FORMAT_PI, PI_AUTH_FILE,
};
use hulahoop_core::LOGIN_SYNC_SECS;
use serde_json::{json, Value};
use uuid::Uuid;

fn descriptor(format: &str) -> Value {
    let (file, key) = match format {
        FORMAT_CLAUDE => (CLAUDE_CREDENTIALS_FILE, Value::Null),
        _ => (PI_AUTH_FILE, json!("openai-codex")),
    };
    json!({"connector": "some-sub", "row": Uuid::now_v7(), "file": file, "key": key,
           "format": format})
}

fn newer() -> Value {
    json!({"type": "oauth", "access": "invented-access-2", "refresh": "invented-refresh-2",
           "expires": 2_000})
}

/// A descriptor from a server that knows no versions still reads, as
/// version 0; one that carries a version keeps it.
#[test]
fn a_descriptor_carries_the_version_it_was_issued_at() {
    let old: Refresh = serde_json::from_value(descriptor(FORMAT_PI)).unwrap();
    assert_eq!(old.version, 0);
    let mut given = descriptor(FORMAT_PI);
    given["version"] = json!(7);
    let given: Refresh = serde_json::from_value(given).unwrap();
    assert_eq!(given.version, 7);
    assert_eq!(serde_json::to_value(&given).unwrap()["version"], 7);
}

/// In a Pi `auth.json` only the descriptor's provider changes: the other
/// providers' logins stay as they were.
#[test]
fn a_pi_file_takes_the_entry_and_keeps_its_other_logins() {
    let refresh: Refresh = serde_json::from_value(descriptor(FORMAT_PI)).unwrap();
    let contents = json!({
        "openai-codex": {"type": "oauth", "access": "invented-access-1",
                         "refresh": "invented-refresh-1", "expires": 1_000},
        "opencode-go": {"type": "api_key", "key": "invented-key"},
    })
    .to_string();
    let written: Value =
        serde_json::from_str(&refresh.with_entry(&contents, &newer()).unwrap()).unwrap();
    assert_eq!(written["openai-codex"]["access"], "invented-access-2");
    assert_eq!(written["openai-codex"]["refresh"], "invented-refresh-2");
    assert_eq!(written["openai-codex"]["expires"], 2_000);
    assert_eq!(
        written["opencode-go"],
        json!({"type": "api_key", "key": "invented-key"})
    );
    assert_eq!(refresh.entry_in(&written.to_string()).unwrap(), newer());
}

/// In a Claude Code session file the tokens and the expiry change; what
/// Claude Code keeps beside them (subscription type, scopes the entry lacks)
/// stays.
#[test]
fn a_claude_file_takes_the_tokens_and_keeps_the_rest() {
    let refresh: Refresh = serde_json::from_value(descriptor(FORMAT_CLAUDE)).unwrap();
    let contents = json!({
        "claudeAiOauth": {"accessToken": "invented-access-1", "refreshToken": "invented-refresh-1",
                          "expiresAt": 1_000, "scopes": ["user:inference"],
                          "subscriptionType": "max"},
        "other": {"kept": true},
    })
    .to_string();
    let written: Value =
        serde_json::from_str(&refresh.with_entry(&contents, &newer()).unwrap()).unwrap();
    let oauth = &written["claudeAiOauth"];
    assert_eq!(oauth["accessToken"], "invented-access-2");
    assert_eq!(oauth["refreshToken"], "invented-refresh-2");
    assert_eq!(oauth["expiresAt"], 2_000);
    assert_eq!(oauth["scopes"], json!(["user:inference"]));
    assert_eq!(oauth["subscriptionType"], "max");
    assert_eq!(written["other"], json!({"kept": true}));

    let mut scoped = newer();
    scoped["scopes"] = json!(["user:inference", "user:profile"]);
    let written: Value =
        serde_json::from_str(&refresh.with_entry(&contents, &scoped).unwrap()).unwrap();
    assert_eq!(
        written["claudeAiOauth"]["scopes"],
        json!(["user:inference", "user:profile"])
    );
}

/// A file that is not the JSON the descriptor expects is left alone.
#[test]
fn a_file_that_is_not_json_takes_no_entry() {
    for format in [FORMAT_PI, FORMAT_CLAUDE] {
        let refresh: Refresh = serde_json::from_value(descriptor(format)).unwrap();
        assert!(refresh.with_entry("not json", &newer()).is_none());
    }
}

/// Both harnesses' expired-session endings are recognised from their own
/// output; a refused API key, which Claude Code also reports as
/// `authentication_failed`, is not an expired session.
#[test]
fn an_expired_session_is_told_from_a_refused_key() {
    let claude = r#"{"type":"result","subtype":"error","is_error":true,"error":"authentication_failed","result":"Failed to authenticate: OAuth session expired and could not be refreshed"}"#;
    assert!(session_expired(claude));
    let pi = r#"Error: Authentication failed for "anthropic". Credentials may have expired or network is unavailable. Run '/login anthropic' to re-authenticate."#;
    assert!(session_expired(pi));

    let refused_key = r#"{"type":"result","is_error":true,"error":"authentication_failed","result":"Invalid API key · Please run /login"}"#;
    assert!(!session_expired(refused_key));
    assert!(!session_expired("authentication_failed"));
    assert!(!session_expired(
        r#"Authentication failed for "anthropic"."#
    ));
    assert!(!session_expired(""));
}

/// The runner and the server sync a live sign-in every few seconds: often
/// enough that a refresh reaches the other runs before their own token runs
/// out.
#[test]
fn a_sign_in_is_synced_every_two_seconds() {
    assert_eq!(LOGIN_SYNC_SECS, 2);
}

//! Which stored login a run gets, and what the runner writes from it.

use super::Engine;
use crate::db::Db;
use hulahoop_core::Adapter;
use serde_json::{json, Value};

async fn engine() -> (Engine, std::path::PathBuf) {
    let directory =
        std::env::temp_dir().join(format!("hulahoop-credential-{}", uuid::Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    db.seed_local().await.unwrap();
    let mut engine = Engine::new(db);
    // No Pi: a login about to expire is not refreshed against a real
    // provider, and the run goes ahead with the stored one.
    engine.pi_bin = directory.join("no-pi");
    (engine, directory)
}

fn oauth(access: &str, expires: i64) -> Value {
    json!({"type": "oauth", "access": access, "refresh": format!("{access}-refresh"), "expires": expires})
}

/// Milliseconds from now, as an OAuth login's `expires`.
fn in_ms(offset: i64) -> i64 {
    super::now_ms() + offset
}

const HOUR: i64 = 60 * 60 * 1000;

/// A fake Pi that refreshes a Codex login: it checks it was asked the
/// right thing with only that login in its home, counts its calls, prints
/// a bearer token and writes a login expiring in five hours.
fn fake_refreshing_pi(directory: &std::path::Path, exit: i32) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(directory).unwrap();
    let pi = directory.join("refreshing-pi");
    let count = directory.join("refresh-count");
    std::fs::write(
            &pi,
            format!(
                r#"#!/bin/sh
echo x >> '{count}'
[ "$*" = "auth print-bearer-token --provider openai-codex --min-expiry 30m" ] || exit 9
grep -q '"access":"stale"' "$HOME/.pi/agent/auth.json" || exit 8
grep -q anthropic "$HOME/.pi/agent/auth.json" && exit 7
sleep 0.2
expires=$(( $(date +%s) * 1000 + 5 * 3600 * 1000 ))
printf '{{"openai-codex":{{"type":"oauth","access":"refreshed","refresh":"refreshed-refresh","expires":%s,"accountId":"acc"}}}}' "$expires" > "$HOME/.pi/agent/auth.json"
echo bearer-token-that-must-not-be-kept
exit {exit}
"#,
                count = count.display()
            ),
        )
        .unwrap();
    std::fs::set_permissions(&pi, std::fs::Permissions::from_mode(0o755)).unwrap();
    pi
}

fn refresh_calls(directory: &std::path::Path) -> usize {
    std::fs::read_to_string(directory.join("refresh-count"))
        .map(|calls| calls.lines().count())
        .unwrap_or(0)
}

/// The one `auth.json` a Pi credential carries, parsed.
fn auth_file(credential: &crate::connectors::Credential) -> Value {
    assert_eq!(
        credential.files.len(),
        1,
        "{:?}",
        credential.files.iter().map(|f| &f.0).collect::<Vec<_>>()
    );
    assert_eq!(credential.files[0].0, ".pi/agent/auth.json");
    serde_json::from_str(&credential.files[0].1).unwrap()
}

/// The refusal a Pi launch gets when no connector serves its model, as text.
async fn refusal(engine: &Engine, connector: Option<&str>, model: Option<&str>) -> String {
    match engine.agent_credential(Adapter::Pi, connector, model).await {
        Ok(credential) => panic!(
            "{connector:?} {model:?} was given a credential from {}",
            credential.source()
        ),
        Err(error) => error.to_string(),
    }
}

/// Pi has no login of its own and never falls back to the host's: with
/// nothing stored for the model's provider the launch is refused, naming
/// the connectors that would serve it.
#[tokio::test]
async fn nothing_stored_refuses_a_pi_run_and_names_the_connector() {
    let (engine, directory) = engine().await;
    let model = "anthropic/claude-sonnet-4-5";
    assert_eq!(
        refusal(&engine, None, Some(model)).await,
        format!(
            "Pi cannot run {model}: no Claude subscription or Claude API key is connected. \
             Connect one in Connectors, then start the run again."
        )
    );
    let _ = std::fs::remove_dir_all(directory);
}

/// A model whose provider no connector serves, or a model with no provider,
/// is refused with the list of providers that can be used.
#[tokio::test]
async fn a_provider_without_an_entry_is_refused() {
    let (engine, directory) = engine().await;
    engine
        .set_agent_key("claude-api", "sk-ant-api-key")
        .await
        .unwrap();
    for model in ["kimi-coding/k2", "no-provider"] {
        assert_eq!(
            refusal(&engine, None, Some(model)).await,
            format!(
                "Pi cannot run {model}: no connector serves its provider. Pick a model served by \
                 Claude subscription, Claude API key, Codex subscription or OpenCode Go key, \
                 or connect one in Connectors."
            )
        );
    }
    let no_model = refusal(&engine, None, None).await;
    assert!(no_model.starts_with("Pi cannot run : "), "{no_model}");

    // A connected entry for another provider does not serve the model.
    let chosen = refusal(&engine, Some("claude-api"), Some("opencode-go/glm-5")).await;
    assert_eq!(
        chosen,
        "Pi cannot run opencode-go/glm-5: no OpenCode Go key is connected. \
         Connect one in Connectors, then start the run again."
    );
    let _ = std::fs::remove_dir_all(directory);
}

#[tokio::test]
async fn an_anthropic_model_takes_the_subscription_before_the_key_unless_the_agent_chose() {
    let (engine, directory) = engine().await;
    engine
        .set_agent_key("claude-api", "sk-ant-api-key")
        .await
        .unwrap();
    engine
        .set_agent_oauth("claude-sub", &oauth("sub-access", 10), "signed in")
        .await
        .unwrap();
    let model = Some("anthropic/claude-sonnet-4-5");

    let automatic = engine
        .agent_credential(Adapter::Pi, None, model)
        .await
        .unwrap();
    assert_eq!(automatic.source(), "Claude subscription");
    assert_eq!(
        auth_file(&automatic),
        json!({"anthropic": oauth("sub-access", 10)})
    );
    assert_eq!(automatic.billing(), "subscription");
    let refresh = automatic.refresh.expect("an OAuth login is handed back");
    assert_eq!(
        (refresh.connector.as_str(), refresh.key.as_deref()),
        ("claude-sub", Some("anthropic"))
    );

    let chosen = engine
        .agent_credential(Adapter::Pi, Some("claude-api"), model)
        .await
        .unwrap();
    assert_eq!(chosen.source(), "Claude API key");
    assert_eq!(
        auth_file(&chosen),
        json!({"anthropic": {"type": "api_key", "key": "sk-ant-api-key"}})
    );
    assert_eq!(chosen.billing(), "api");
    assert!(chosen.refresh.is_none());
    let _ = std::fs::remove_dir_all(directory);
}

/// A choice that cannot serve the model is ignored; the model's provider
/// decides, and the file holds that provider's entry and nothing else.
#[tokio::test]
async fn a_choice_for_another_provider_is_ignored_and_the_file_holds_one_entry() {
    let (engine, directory) = engine().await;
    engine
        .set_agent_key("claude-api", "sk-ant-api-key")
        .await
        .unwrap();
    engine
        .set_agent_key("opencode-go", "ocg-key")
        .await
        .unwrap();
    engine
        .set_agent_oauth("codex-sub", &oauth("codex-access", 10), "signed in")
        .await
        .unwrap();

    let credential = engine
        .agent_credential(Adapter::Pi, Some("claude-api"), Some("opencode-go/glm-5"))
        .await
        .unwrap();
    assert_eq!(credential.source(), "OpenCode Go key");
    assert_eq!(credential.entry.map(|entry| entry.id), Some("opencode-go"));
    assert_eq!(
        auth_file(&credential),
        json!({"opencode-go": {"type": "api_key", "key": "ocg-key"}})
    );
    assert_eq!(credential.billing(), "subscription");

    let codex = engine
        .agent_credential(Adapter::Pi, None, Some("openai-codex/gpt-5.1-codex"))
        .await
        .unwrap();
    assert_eq!(
        auth_file(&codex),
        json!({"openai-codex": oauth("codex-access", 10)})
    );
    let _ = std::fs::remove_dir_all(directory);
}

/// A `claude setup-token` token reaches Pi in the environment, with no file.
#[tokio::test]
async fn a_setup_token_reaches_pi_in_the_environment() {
    let (engine, directory) = engine().await;
    let token = "sk-ant-oat01-a-long-lived-setup-token";
    engine.set_agent_token("claude-sub", token).await.unwrap();
    let credential = engine
        .agent_credential(Adapter::Pi, None, Some("anthropic/claude-opus-4-5"))
        .await
        .unwrap();
    assert_eq!(
        credential.env,
        vec![("ANTHROPIC_OAUTH_TOKEN".to_string(), token.to_string())]
    );
    assert!(credential.files.is_empty());
    assert!(credential.refresh.is_none());
    assert_eq!(credential.source(), "Claude subscription");
    let _ = std::fs::remove_dir_all(directory);
}

/// Claude Code runs get exactly what they got before: the key or the setup
/// token in the environment, and no file.
#[tokio::test]
async fn a_claude_code_run_keeps_its_environment() {
    let (engine, directory) = engine().await;
    engine
        .set_agent_key("claude-api", "sk-ant-api-key")
        .await
        .unwrap();
    let token = "sk-ant-oat01-a-long-lived-setup-token";
    engine.set_agent_token("claude-sub", token).await.unwrap();

    let automatic = engine
        .agent_credential(Adapter::ClaudeCode, None, Some("sonnet"))
        .await
        .unwrap();
    assert_eq!(
        automatic.env,
        vec![("CLAUDE_CODE_OAUTH_TOKEN".to_string(), token.to_string())]
    );
    assert!(automatic.files.is_empty());
    assert!(automatic.refresh.is_none());
    assert_eq!(automatic.billing(), "subscription");

    let keyed = engine
        .agent_credential(Adapter::ClaudeCode, Some("claude-api"), Some("sonnet"))
        .await
        .unwrap();
    assert_eq!(
        keyed.env,
        vec![(
            "ANTHROPIC_API_KEY".to_string(),
            "sk-ant-api-key".to_string()
        )]
    );
    assert!(keyed.files.is_empty());
    assert_eq!(keyed.billing(), "api");

    // A Pi entry chosen for a Claude Code agent is not Claude Code's to use.
    let other = engine
        .agent_credential(Adapter::ClaudeCode, Some("opencode-go"), Some("sonnet"))
        .await
        .unwrap();
    assert_eq!(other.source(), "Claude subscription");
    let _ = std::fs::remove_dir_all(directory);
}

/// A signed-in Claude subscription reaches Claude Code as the session file
/// Claude Code reads, and is handed back in that format.
#[tokio::test]
async fn a_claude_sign_in_becomes_a_claude_code_session_file() {
    let (engine, directory) = engine().await;
    engine
        .set_agent_oauth("claude-sub", &oauth("sub-access", 42), "signed in")
        .await
        .unwrap();
    let credential = engine
        .agent_credential(Adapter::ClaudeCode, None, Some("opus"))
        .await
        .unwrap();
    assert!(credential.env.is_empty());
    assert_eq!(credential.files.len(), 1);
    assert_eq!(credential.files[0].0, ".claude/.credentials.json");
    let file: Value = serde_json::from_str(&credential.files[0].1).unwrap();
    assert_eq!(
        file,
        json!({"claudeAiOauth": {
            "accessToken": "sub-access",
            "refreshToken": "sub-access-refresh",
            "expiresAt": 42,
            "scopes": ["user:inference", "user:profile", "user:sessions:claude_code"],
            "subscriptionType": null,
        }})
    );
    let refresh = credential.refresh.unwrap();
    assert_eq!((refresh.format.as_str(), refresh.key), ("claude", None));
    let _ = std::fs::remove_dir_all(directory);
}

async fn stored_access(engine: &Engine) -> Value {
    let entry = crate::connectors::entry("codex-sub").unwrap();
    let secrets = engine.secrets(entry).await.unwrap().unwrap();
    serde_json::from_str::<Value>(&secrets.oauth.unwrap()).unwrap()["access"].clone()
}

/// A refreshed login is kept only when it is newer and for the row the run
/// was given; a row replaced since (a new sign-in) ignores it.
#[tokio::test]
async fn a_refreshed_login_is_kept_only_when_newer_and_for_the_same_row() {
    let (engine, directory) = engine().await;
    let mut first = oauth("first", in_ms(HOUR));
    first["email"] = json!("me@example.com");
    first["accountId"] = json!("acc-1");
    engine
        .set_agent_oauth("codex-sub", &first, "signed in")
        .await
        .unwrap();
    let entry = crate::connectors::entry("codex-sub").unwrap();
    let row = engine.secrets(entry).await.unwrap().unwrap().row;
    let connected_at = engine.connection("codex-sub").await.unwrap().connected_at;
    let mut newer = oauth("newer", in_ms(2 * HOUR));
    newer["planted"] = json!("not a login field");
    assert!(engine
        .store_refreshed_oauth("codex-sub", row, &newer)
        .await
        .unwrap());
    assert_eq!(stored_access(&engine).await, "newer");
    let stored: Value =
        serde_json::from_str(&engine.secrets(entry).await.unwrap().unwrap().oauth.unwrap())
            .unwrap();
    assert_eq!(
        stored["email"], "me@example.com",
        "merged over the stored entry"
    );
    assert_eq!(stored["accountId"], "acc-1");
    assert!(stored.get("planted").is_none());
    assert_eq!(
        engine.connection("codex-sub").await.unwrap().connected_at,
        connected_at,
        "a refresh is not a new connection"
    );
    assert!(!engine
        .store_refreshed_oauth("codex-sub", row, &oauth("older", in_ms(HOUR + HOUR / 2)))
        .await
        .unwrap());
    assert_eq!(stored_access(&engine).await, "newer");

    // Not a login a refresh produces: already expired, or good for years.
    for planted in [
        oauth("expired", in_ms(-HOUR)),
        oauth("forever", in_ms(31 * 24 * HOUR)),
        json!({"type": "oauth", "access": "no-refresh", "expires": in_ms(3 * HOUR)}),
    ] {
        assert!(!engine
            .store_refreshed_oauth("codex-sub", row, &planted)
            .await
            .unwrap());
    }
    assert_eq!(stored_access(&engine).await, "newer");

    engine
        .set_agent_oauth(
            "codex-sub",
            &oauth("signed-in-again", in_ms(HOUR / 2)),
            "signed in",
        )
        .await
        .unwrap();
    assert!(!engine
        .store_refreshed_oauth("codex-sub", row, &oauth("stale-run", in_ms(9 * HOUR)))
        .await
        .unwrap());
    assert_eq!(stored_access(&engine).await, "signed-in-again");
    let _ = std::fs::remove_dir_all(directory);
}

/// A login about to expire is refreshed once, centrally, before runs get
/// it: two claims at once start Pi once and both carry the new login. A
/// login with time left is not refreshed, and a refresh that fails leaves
/// the run on the stored login.
#[tokio::test]
async fn a_login_about_to_expire_is_refreshed_once_before_the_run() {
    let (mut engine, directory) = engine().await;
    engine.pi_bin = fake_refreshing_pi(&directory, 0);
    engine
        .set_agent_oauth("claude-sub", &oauth("claude", in_ms(HOUR / 4)), "signed in")
        .await
        .unwrap();
    engine
        .set_agent_oauth("codex-sub", &oauth("stale", in_ms(HOUR / 4)), "signed in")
        .await
        .unwrap();
    let model = Some("openai-codex/gpt-5.1-codex");
    let (first, second) = tokio::join!(
        engine.agent_credential(Adapter::Pi, None, model),
        engine.agent_credential(Adapter::Pi, None, model),
    );
    for credential in [first.unwrap(), second.unwrap()] {
        let login = &auth_file(&credential)["openai-codex"];
        assert_eq!(login["access"], "refreshed");
        assert_eq!(login["accountId"], "acc");
    }
    assert_eq!(refresh_calls(&directory), 1, "one refresh for both claims");
    assert_eq!(stored_access(&engine).await, "refreshed");

    // Five hours left: nothing to do.
    engine
        .agent_credential(Adapter::Pi, None, model)
        .await
        .unwrap();
    assert_eq!(refresh_calls(&directory), 1);
    // Nothing is left behind in the private homes.
    assert_eq!(
        std::fs::read_dir(directory.join("signin"))
            .map(|entries| entries.count())
            .unwrap_or(0),
        0
    );

    let (mut failing, failing_directory) = self::engine().await;
    failing.pi_bin = fake_refreshing_pi(&failing_directory, 1);
    failing
        .set_agent_oauth("codex-sub", &oauth("stale", in_ms(HOUR / 4)), "signed in")
        .await
        .unwrap();
    let credential = failing
        .agent_credential(Adapter::Pi, None, model)
        .await
        .unwrap();
    assert_eq!(auth_file(&credential)["openai-codex"]["access"], "stale");
    assert_eq!(refresh_calls(&failing_directory), 1);
    let _ = std::fs::remove_dir_all(failing_directory);
    let _ = std::fs::remove_dir_all(directory);
}

/// A chosen entry that serves the model but is not connected is skipped
/// like an unserved one: the provider's other entries come next.
#[tokio::test]
async fn a_chosen_entry_that_is_not_connected_falls_back_to_the_providers_others() {
    let (engine, directory) = engine().await;
    engine
        .set_agent_key("claude-api", "sk-ant-api-key")
        .await
        .unwrap();
    let credential = engine
        .agent_credential(
            Adapter::Pi,
            Some("claude-sub"),
            Some("anthropic/claude-sonnet-4-5"),
        )
        .await
        .unwrap();
    assert_eq!(credential.source(), "Claude API key");
    assert_eq!(
        auth_file(&credential),
        json!({"anthropic": {"type": "api_key", "key": "sk-ant-api-key"}})
    );
    let _ = std::fs::remove_dir_all(directory);
}

#[tokio::test]
async fn a_plan_is_checked_and_fills_in_cost_control() {
    let (engine, directory) = engine().await;
    let workspace: (uuid::Uuid,) = sqlx::query_as("select id from workspaces limit 1")
        .fetch_one(&engine.db.pool)
        .await
        .unwrap();
    let error = engine
        .set_connector_plan("opencode-go", Some("go"))
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("connect OpenCode Go key"),
        "{error}"
    );

    engine
        .set_agent_key("opencode-go", "ocg-key")
        .await
        .unwrap();
    assert!(engine
        .set_connector_plan("opencode-go", Some("max"))
        .await
        .is_err());
    assert!(engine
        .set_connector_plan("claude-api", Some("pro"))
        .await
        .is_err());
    crate::cost::save_plan(
        &engine.db,
        workspace.0,
        "opencode-go",
        "Mine",
        1.0,
        Some(5_000),
    )
    .await
    .unwrap();

    let connection = engine
        .set_connector_plan("opencode-go", Some("go-plus"))
        .await
        .unwrap();
    assert_eq!(connection.plan.as_deref(), Some("go-plus"));
    assert_eq!(connection.plans.len(), 3);
    let plans: Vec<(String, f64, Option<i64>)> = sqlx::query_as(
            "select label, monthly_fee_usd, allowance_tokens from cost_plans where connector_id = 'opencode-go'",
        )
        .fetch_all(&engine.db.pool)
        .await
        .unwrap();
    assert_eq!(
        plans,
        vec![("OpenCode Go key · Go Plus".to_string(), 40.0, Some(5_000))]
    );

    // A plan without a published fee, or none, leaves Cost control alone.
    engine
        .set_agent_token("claude-sub", "sk-ant-oat01-a-long-lived-setup-token")
        .await
        .unwrap();
    engine
        .set_connector_plan("claude-sub", Some("team"))
        .await
        .unwrap();
    let cleared = engine
        .set_connector_plan("opencode-go", None)
        .await
        .unwrap();
    assert!(cleared.plan.is_none());
    let count: (i64,) = sqlx::query_as("select count(*) from cost_plans")
        .fetch_one(&engine.db.pool)
        .await
        .unwrap();
    assert_eq!(count.0, 1);
    let gone = engine.clear_connection("opencode-go").await.unwrap();
    assert!(gone.plan.is_none() && !gone.connected);
    let _ = std::fs::remove_dir_all(directory);
}

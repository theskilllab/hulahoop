use super::*;
use std::env;
use std::fs;
use std::fs::Permissions;

const CLAUDE_REPLY: &str = r#"{"type":"control_response","response":{"subtype":"success","request_id":"hulahoop-models","response":{"commands":[],"models":[
        {"value":"default","resolvedModel":"claude-new-9","displayName":"Default (recommended)","description":"New 9"},
        {"value":"new","resolvedModel":"claude-new-9","displayName":"New 9","description":"For hard work"},
        {"value":"claude-old-1","resolvedModel":"claude-old-1","displayName":""}]}}}"#;

#[test]
fn claude_codes_reply_becomes_the_choices_under_its_own_names() {
    let models = parse_claude_models(&CLAUDE_REPLY.replace('\n', ""));
    let listed: Vec<(&str, &str)> = models
        .iter()
        .map(|model| (model.id.as_str(), model.label.as_str()))
        .collect();
    // `default` is not a model; a model without a name shows its id.
    assert_eq!(listed, [("new", "New 9"), ("claude-old-1", "claude-old-1")]);
    assert!(parse_claude_models("").is_empty());
    assert!(parse_claude_models(r#"{"response":{"response":{}}}"#).is_empty());
}

/// The list is whatever the binary answers, asked without a prompt, in an
/// empty home, with the login in the environment.
#[tokio::test]
async fn the_claude_code_list_is_asked_of_claude_code() {
    use std::os::unix::fs::PermissionsExt;
    let directory = env::temp_dir().join(format!("hh-claude-{}", uuid::Uuid::now_v7()));
    fs::create_dir_all(&directory).unwrap();
    let seen = directory.join("seen");
    let reply = directory.join("reply.json");
    fs::write(&reply, CLAUDE_REPLY.replace('\n', "")).unwrap();
    let claude = directory.join("claude");
    fs::write(
            &claude,
            format!(
                "#!/bin/sh\nread request\nprintf '%s %s %s\\n' \"$HOME\" \"$CLAUDE_CODE_OAUTH_TOKEN\" \"$request\" > {}\necho '{{\"type\":\"system\"}}'\ncat {}\necho\nsleep 30\n",
                seen.display(),
                reply.display()
            ),
        )
        .unwrap();
    fs::set_permissions(&claude, Permissions::from_mode(0o755)).unwrap();
    let env = vec![(
        "CLAUDE_CODE_OAUTH_TOKEN".to_string(),
        "the-token".to_string(),
    )];

    let models = claude_catalogue(&claude, &env).await;
    assert_eq!(models.len(), 2);
    assert_eq!(models[0].id, "new");
    let seen_text = fs::read_to_string(&seen).unwrap();
    assert!(seen_text.contains("hulahoop-claude-models-"), "{seen_text}");
    assert!(seen_text.contains(" the-token "), "{seen_text}");
    assert!(
        seen_text.contains("\"subtype\":\"initialize\""),
        "{seen_text}"
    );

    // Reused: a binary that has since gone still answers from the cache.
    fs::remove_file(&claude).unwrap();
    assert_eq!(claude_catalogue(&claude, &env).await.len(), 2);
    // A binary that cannot be started gives an empty list, and it is not kept.
    let missing = directory.join("no-claude");
    assert!(claude_catalogue(&missing, &[]).await.is_empty());
    let _ = fs::remove_dir_all(&directory);
}

#[test]
fn a_list_price_carries_the_cache_rates_the_store_publishes() {
    let home = env::temp_dir().join(format!("hh-prices-{}", uuid::Uuid::now_v7()));
    fs::create_dir_all(&home).unwrap();
    fs::write(
            home.join("models-store.json"),
            r#"{
              "anthropic": { "models": [
                { "id": "claude-opus-5-5", "cost": { "input": 4, "output": 20, "cacheRead": 0.2, "cacheWrite": 5 } }
              ] },
              "opencode-go": { "models": [
                { "id": "deepseek-v4.1-flash", "cost": { "input": 0.15, "output": 0.6, "cacheRead": 0.003 } },
                { "id": "no-price" }
              ] }
            }"#,
        )
        .unwrap();
    assert_eq!(
        list_price_in(&home, "anthropic/claude-opus-5-5"),
        Some(ListPrice {
            input: 4.0,
            output: 20.0,
            cache_read: Some(0.2),
            cache_write: Some(5.0)
        })
    );
    let deepseek = list_price_in(&home, "opencode-go/deepseek-v4.1-flash").unwrap();
    assert_eq!(deepseek.cache_read, Some(0.003));
    assert_eq!(deepseek.cache_write, None);
    assert_eq!(list_price_in(&home, "opencode-go/no-price"), None);
    assert_eq!(list_price_in(&home, "opencode-go/unknown"), None);
    assert_eq!(list_price_in(&home, "sonnet"), None);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn the_model_list_is_read_for_the_wanted_providers() {
    let output = "provider      model              context  max-out  thinking  images\n\
                      anthropic     claude-haiku-4-5   200K     64K      yes       yes\n\
                      openai-codex  gpt-5.1-codex      262.1K   128K     yes       no\n\
                      openrouter    some/model         1M       1M       no        no\n";
    let models = parse_model_list(output, &["openai-codex", "anthropic"]);
    let ids: Vec<_> = models.iter().map(|model| model.id.as_str()).collect();
    assert_eq!(
        ids,
        ["anthropic/claude-haiku-4-5", "openai-codex/gpt-5.1-codex"]
    );
    assert_eq!(models[0].context_window, Some(200_000));
    assert_eq!(models[1].context_window, Some(262_100));
    assert_eq!(models[1].provider, "openai-codex");
}

/// A provider only a connector serves is listed from Pi's catalogue, which
/// a fake Pi stands in for here.
#[tokio::test]
async fn a_connected_provider_lists_models_from_pi() {
    use std::os::unix::fs::PermissionsExt;
    let dir = env::temp_dir().join(format!("hulahoop-models-{}", uuid::Uuid::now_v7()));
    fs::create_dir_all(&dir).unwrap();
    let pi = dir.join("pi");
    fs::write(
        &pi,
        "#!/bin/sh\ngrep -q opencode-go \"$HOME/.pi/agent/auth.json\" || exit 1\n\
             echo 'provider     model   context  max-out  thinking  images'\n\
             echo 'opencode-go  glm-5   200K     64K      yes       no'\n",
    )
    .unwrap();
    fs::set_permissions(&pi, Permissions::from_mode(0o755)).unwrap();
    let models = catalogue_models(&pi, &["opencode-go"]).await;
    assert_eq!(models.len(), 1);
    assert_eq!(models[0].id, "opencode-go/glm-5");
    let _ = fs::remove_dir_all(dir);
}

/// Asking again within the cache's lifetime, in any provider order, does
/// not start Pi again.
#[tokio::test]
async fn a_listing_is_reused() {
    use std::os::unix::fs::PermissionsExt;
    let dir = env::temp_dir().join(format!("hulahoop-models-{}", uuid::Uuid::now_v7()));
    fs::create_dir_all(&dir).unwrap();
    let pi = dir.join("pi");
    let count = dir.join("count");
    fs::write(
        &pi,
        format!(
            "#!/bin/sh\necho x >> '{}'\n\
                 echo 'opencode-go  glm-5   200K     64K      yes       no'\n\
                 echo 'openai-codex  gpt-5   200K     64K      yes       no'\n",
            count.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&pi, Permissions::from_mode(0o755)).unwrap();
    let first = cached_catalogue_models(&pi, &["opencode-go", "openai-codex"]).await;
    let (second, third) = tokio::join!(
        cached_catalogue_models(&pi, &["openai-codex", "opencode-go"]),
        cached_catalogue_models(&pi, &["opencode-go", "openai-codex"]),
    );
    assert_eq!(first.len(), 2);
    assert_eq!(second.len(), 2);
    assert_eq!(third.len(), 2);
    assert_eq!(fs::read_to_string(&count).unwrap().lines().count(), 1);
    let _ = fs::remove_dir_all(dir);
}

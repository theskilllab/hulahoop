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

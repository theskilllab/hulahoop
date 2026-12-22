use super::*;

#[test]
fn a_pi_entry_becomes_a_claude_session_file_with_default_scopes() {
    let entry = json!({"type": "oauth", "access": "a", "refresh": "r", "expires": 5});
    let file = claude_credentials_from_pi(&entry);
    assert_eq!(file["claudeAiOauth"]["accessToken"], "a");
    assert_eq!(file["claudeAiOauth"]["refreshToken"], "r");
    assert_eq!(file["claudeAiOauth"]["expiresAt"], 5);
    assert_eq!(file["claudeAiOauth"]["scopes"], json!(CLAUDE_OAUTH_SCOPES));
    assert!(file["claudeAiOauth"]["subscriptionType"].is_null());
    assert_eq!(pi_entry_from_claude(&file).unwrap()["access"], "a");
}

#[test]
fn a_refresh_reads_its_entry_in_either_format() {
    let row = Uuid::now_v7();
    let pi = Refresh {
        connector: "codex-sub".into(),
        row,
        file: PI_AUTH_FILE.into(),
        key: Some("openai-codex".into()),
        format: FORMAT_PI.into(),
        version: 0,
    };
    let contents = r#"{"openai-codex":{"type":"oauth","access":"x","refresh":"y","expires":9}}"#;
    assert_eq!(pi.entry_in(contents).unwrap()["expires"], 9);
    assert!(pi
        .entry_in(r#"{"openai-codex":{"type":"api_key","key":"k"}}"#)
        .is_none());
    let claude = Refresh {
        connector: "claude-sub".into(),
        row,
        file: CLAUDE_CREDENTIALS_FILE.into(),
        key: None,
        format: FORMAT_CLAUDE.into(),
        version: 0,
    };
    let contents = r#"{"claudeAiOauth":{"accessToken":"a","refreshToken":"r","expiresAt":7}}"#;
    assert_eq!(claude.entry_in(contents).unwrap()["refresh"], "r");
    assert!(claude.entry_in("not json").is_none());
}

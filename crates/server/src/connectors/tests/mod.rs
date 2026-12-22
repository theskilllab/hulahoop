use super::*;
use crate::decision::{DEFAULT_MODEL, ENTRY};
use std::collections::HashSet;

#[test]
fn every_entry_has_a_unique_id_and_a_known_group() {
    let mut ids = HashSet::new();
    for entry in ENTRIES {
        assert!(ids.insert(entry.id), "duplicate id {}", entry.id);
        assert!(
            [GROUP_SOURCE, GROUP_AGENT, GROUP_DECISION].contains(&entry.group),
            "{} has an unknown group",
            entry.id
        );
    }
}

/// The decision model is a connector, but no agent runs on it: it must
/// never be offered as a harness's credential or handed to a run.
#[test]
fn the_decision_model_powers_no_harness() {
    assert!(entry(ENTRY).is_some());
    assert!(harnesses(ENTRY).is_empty());
    for adapter in [Adapter::ClaudeCode, Adapter::Pi, Adapter::Fake] {
        assert!(for_adapter(adapter).iter().all(|entry| entry.id != ENTRY));
    }
    assert_eq!(plans(ENTRY)[0].id, DEFAULT_MODEL);
}

#[test]
fn claude_offers_two_ways_to_pay() {
    let kinds: Vec<_> = for_adapter(Adapter::ClaudeCode)
        .iter()
        .map(|entry| entry.kind)
        .collect();
    assert_eq!(kinds, vec![KIND_SUBSCRIPTION, KIND_API_KEY]);
}

#[test]
fn each_entry_names_the_harnesses_it_powers() {
    assert_eq!(harnesses("claude-sub"), ["claude_code", "pi"]);
    assert_eq!(harnesses("claude-api"), ["claude_code", "pi"]);
    assert_eq!(harnesses("codex-sub"), ["pi"]);
    assert_eq!(harnesses("opencode-go"), ["pi"]);
    assert!(harnesses("github").is_empty());
}

/// Pi has no login of its own: it signs in through the per-provider
/// entries only.
#[test]
fn there_is_no_pi_login_entry() {
    assert!(entry("pi").is_none());
    assert!(ENTRIES.iter().all(|entry| entry.provider != "pi"));
    assert!(harnesses("pi").is_empty());
    assert!(for_adapter(Adapter::Pi)
        .iter()
        .all(|entry| entry.pi_provider.is_some()));
}

#[test]
fn a_handed_back_login_must_look_like_one() {
    let now = 1_000_000_000_000_i64;
    let good = json!({"type": "oauth", "access": "a", "refresh": "r", "expires": now + 3_600_000,
                          "accountId": "acc", "planted": "x"});
    let checked = checked_oauth(&good, now).expect("a login");
    assert!(
        checked.get("planted").is_none(),
        "unknown fields are dropped"
    );
    assert_eq!(checked["accountId"], "acc");
    for bad in [
        json!({"type": "api_key", "access": "a", "refresh": "r", "expires": now + 1}),
        json!({"type": "oauth", "access": "", "refresh": "r", "expires": now + 1}),
        json!({"type": "oauth", "access": "a", "expires": now + 1}),
        json!({"type": "oauth", "access": "a", "refresh": "r", "expires": "soon"}),
        json!({"type": "oauth", "access": "a", "refresh": "r", "expires": now - 1}),
        json!({"type": "oauth", "access": "a", "refresh": "r", "expires": 9e15}),
        json!({"type": "oauth", "access": "a", "refresh": "r", "expires": now + 1, "email": 5}),
        json!({"type": "oauth", "access": "a", "refresh": "r", "expires": now + 1, "scopes": "all"}),
    ] {
        assert!(checked_oauth(&bad, now).is_none(), "{bad}");
    }
    let stored = json!({"type": "oauth", "access": "old", "refresh": "old", "expires": 1,
                            "email": "me@example.com", "extra": true});
    let merged = merge_oauth(Some(&stored), checked);
    assert_eq!(merged["access"], "a");
    assert_eq!(merged["email"], "me@example.com");
    assert!(merged.get("extra").is_none());
}

/// A refreshed login lands in a pasted session file without losing the
/// file's own fields; a sign-in alone is converted whole.
#[test]
fn a_pasted_session_file_keeps_its_fields() {
    let pasted = json!({"claudeAiOauth": {"accessToken": "old", "refreshToken": "old", "expiresAt": 1,
                                              "scopes": ["user:inference"], "subscriptionType": "max",
                                              "rateLimitTier": "tier"}});
    let entry = super::entry("claude-sub").unwrap();
    let secrets = Secrets {
        contents: Some(pasted.to_string()),
        oauth: Some(
            json!({"type": "oauth", "access": "new", "refresh": "new2", "expires": 5}).to_string(),
        ),
        ..Secrets::default()
    };
    let credential = claude_code_credential(entry, &secrets);
    let file: Value = serde_json::from_str(&credential.files[0].1).unwrap();
    assert_eq!(file["claudeAiOauth"]["accessToken"], "new");
    assert_eq!(file["claudeAiOauth"]["refreshToken"], "new2");
    assert_eq!(file["claudeAiOauth"]["subscriptionType"], "max");
    assert_eq!(file["claudeAiOauth"]["rateLimitTier"], "tier");

    let pasted_only = Secrets {
        contents: Some(pasted.to_string()),
        ..Secrets::default()
    };
    let credential = claude_code_credential(entry, &pasted_only);
    assert_eq!(credential.files[0].1, pasted.to_string());
}

#[test]
fn an_entry_is_found_by_id_and_by_row() {
    assert_eq!(
        entry("claude-api").map(|entry| entry.kind),
        Some(KIND_API_KEY)
    );
    assert_eq!(
        find(CLAUDE_CODE, KIND_API_KEY).map(|entry| entry.id),
        Some("claude-api")
    );
    assert!(entry("codex").is_none());
}

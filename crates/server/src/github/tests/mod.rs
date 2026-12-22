use super::*;
use rsa::pkcs8::{EncodePrivateKey, LineEnding};

const KEY: &str = include_str!("../../../tests/fixtures/github_app_key.pem");

/// The token `rsa` 0.9 signed for app `271828182845` at `1_800_000_000`
/// with `KEY`. PKCS#1 v1.5 is deterministic, so any later version of the
/// signing code must produce these bytes or GitHub sees a different token.
const RECORDED_TOKEN: &str = "eyJhbGciOiJSUzI1NiIsInR5cCI6IkpXVCJ9.\
        eyJleHAiOjE4MDAwMDA2MDAsImlhdCI6MTc5OTk5OTk0MCwiaXNzIjoiMjcxODI4MTgyODQ1In0.\
        bm62M9q-QN3OjXJsJGDCLohXaPphGg7zw--E6jJ3tldqjmHY4dXoGNL1e0WZP5z5dkqxzwl7LgerpSdW8Ch6\
        xHoHUqrODbSvYYeAReZvhdQqwFhO5v8RKRavXhY_qcUjSV1RhjRi1g-8R_UA9s9lkv6OOrr1_8tPtjlx0kLB\
        U6qXLG1dit2LGQPVq33HXMdzabdB-JrKM1syUB7KNEbcmpSDRo_uHognq-clI3if7px7cwjEx6vf3iFR_NlgL\
        yb9hw_dsM8xhhJdVDpP146frpxSeFW1PQSFhGrwRbPyGG0r_r4Cis3yhkQB073zvuqtn2hcZw-DRHK-khUP6a0MGQ";

#[test]
fn a_token_for_fixed_claims_is_the_one_rsa_0_9_signed() {
    let token = token_at("271828182845", KEY, 1_800_000_000).unwrap();
    assert_eq!(token, RECORDED_TOKEN);
}

#[test]
fn a_pkcs8_key_signs_the_same_token() {
    let pkcs8 = parse_key(KEY)
        .unwrap()
        .to_pkcs8_pem(LineEnding::LF)
        .unwrap();
    assert!(pkcs8.starts_with("-----BEGIN PRIVATE KEY-----"));
    let token = token_at("271828182845", &pkcs8, 1_800_000_000).unwrap();
    assert_eq!(token, RECORDED_TOKEN);
}

#[test]
fn a_bad_key_says_it_is_not_an_rsa_key() {
    let bad = "-----BEGIN RSA PRIVATE KEY-----\nAAAA\n-----END RSA PRIVATE KEY-----";
    let error = mint_token("1", bad).unwrap_err().to_string();
    assert!(
        error.starts_with("this is not an RSA private key in PEM form: "),
        "{error}"
    );
}

mod scoped {
    use super::super::*;
    use axum::extract;
    use axum::extract::State;
    use axum::http::StatusCode;
    use axum::routing::{get, post};
    use axum::Json;
    use serde_json::{json, Value};
    use std::sync::{Arc, Mutex};
    use tokio::net::TcpListener;

    type Seen = Arc<Mutex<Vec<(String, Value)>>>;

    /// A fake GitHub that records every access-token request body and
    /// answers with `status`.
    async fn fake(status: u16, seen: Seen) -> String {
        async fn installation() -> Json<Value> {
            Json(json!({ "id": 77 }))
        }
        async fn mint(
            State((status, seen)): State<(u16, Seen)>,
            extract::Path(id): extract::Path<i64>,
            body: String,
        ) -> (StatusCode, Json<Value>) {
            let parsed = serde_json::from_str(&body).unwrap_or(Value::Null);
            seen.lock().unwrap().push((format!("{id}"), parsed));
            let code = StatusCode::from_u16(status).unwrap();
            if code.is_success() {
                (code, Json(json!({ "token": "ghs_installation" })))
            } else {
                (code, Json(json!({ "message": "permission not granted" })))
            }
        }
        let app = axum::Router::new()
            .route("/repos/{owner}/{repo}/installation", get(installation))
            .route("/app/installations/{id}/access_tokens", post(mint))
            .with_state((status, seen));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        format!("http://{address}")
    }

    #[tokio::test]
    async fn the_agent_token_request_names_one_repository_and_only_read_permissions() {
        let seen = Seen::default();
        let base = fake(201, seen.clone()).await;
        let token = agent_token_at(&reqwest::Client::new(), &base, "jwt", "acme", "widgets")
            .await
            .unwrap();
        assert_eq!(token, "ghs_installation");
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        let body = &seen[0].1;
        assert_eq!(body["repositories"], json!(["widgets"]));
        let permissions = body["permissions"].as_object().unwrap();
        let mut names: Vec<&str> = permissions.keys().map(String::as_str).collect();
        names.sort();
        assert_eq!(
            names,
            [
                "actions",
                "checks",
                "contents",
                "issues",
                "metadata",
                "pull_requests",
                "security_events",
                "statuses"
            ]
        );
        assert!(permissions.values().all(|level| level == "read"));
    }

    #[tokio::test]
    async fn a_refused_agent_token_is_an_error_and_is_not_retried_broader() {
        let seen = Seen::default();
        let base = fake(422, seen.clone()).await;
        let result = agent_token_at(&reqwest::Client::new(), &base, "jwt", "acme", "widgets").await;
        assert!(result.is_err());
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn the_runners_and_pulls_token_request_names_the_repository_only() {
        let seen = Seen::default();
        let base = fake(201, seen.clone()).await;
        installation_token_at(
            &reqwest::Client::new(),
            &base,
            "jwt",
            "acme",
            "widgets",
            &TokenScope::repository(),
        )
        .await
        .unwrap();
        let seen = seen.lock().unwrap();
        assert_eq!(seen[0].1["repositories"], serde_json::json!(["widgets"]));
        assert!(seen[0].1.get("permissions").is_none());
    }
}

#[test]
fn a_complete_key_can_sign() {
    assert!(can_sign(KEY));
}

#[test]
fn a_truncated_key_cannot_sign() {
    let mut lines = KEY.lines();
    let begin = lines.next().unwrap();
    let first = lines.next().unwrap();
    assert!(!can_sign(&format!(
        "{begin}\n{first}\n-----END RSA PRIVATE KEY-----"
    )));
}

#[test]
fn a_token_has_three_segments_and_starts_with_a_header() {
    let token = mint_token("271828182845", KEY).unwrap();
    let parts: Vec<&str> = token.split('.').collect();
    assert_eq!(parts.len(), 3);
    assert!(parts[0].starts_with("eyJ"));
    assert!(parts[2].len() > 16);
}

#[test]
fn graphql_lives_beside_the_rest_api() {
    assert_eq!(
        graphql_url("https://api.github.com"),
        "https://api.github.com/graphql"
    );
    assert_eq!(
        graphql_url("https://ghe.example/api/v3"),
        "https://ghe.example/api/graphql"
    );
}

#[test]
fn base64url_matches_the_known_alphabet_and_drops_padding() {
    assert_eq!(base64url(b"f"), "Zg");
    assert_eq!(base64url(b"fo"), "Zm8");
    assert_eq!(base64url(b"foo"), "Zm9v");
    assert_eq!(base64url(b"foob"), "Zm9vYg");
}

#[test]
fn a_key_that_is_not_rsa_is_refused() {
    assert!(mint_token(
        "1",
        "-----BEGIN RSA PRIVATE KEY-----\nAAAA\n-----END RSA PRIVATE KEY-----"
    )
    .is_err());
}

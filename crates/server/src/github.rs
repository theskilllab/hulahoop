//! GitHub app credentials: the token the loop mints for an app, and the one
//! question the connections list asks about a stored key — can it sign?
//!
//! A GitHub app authenticates as itself with a short-lived RS256 JWT signed by
//! the app's private key; GitHub swaps that for an installation token.
//!
//! The pull request screen reads and writes as a person instead: [`Github`] is a
//! small REST client bound to one token and one API base, so a test can point it
//! at a fake GitHub on localhost.

use anyhow::{anyhow, bail, Context, Result};
use reqwest::header::HeaderMap;
use rsa::pkcs1::DecodeRsaPrivateKey;
use rsa::pkcs1v15::Signature;
use rsa::pkcs1v15::SigningKey;
use rsa::pkcs8::DecodePrivateKey;
use rsa::signature::{SignatureEncoding, Signer};
use rsa::PrivateKey;
use sha2::Sha256;
use std::collections::BTreeSet;
use std::error;
use std::fmt;
use std::fmt::{Display, Formatter};
use std::time::Duration;

pub const PROVIDER: &str = "github";

/// The GitHub API base URL this process talks to: `HULAHOOP_GITHUB_API` when
/// set, GitHub itself otherwise.
pub fn api_base() -> String {
    hulahoop_core::github_api()
}

/// An HTTP client with deadlines. A GitHub call that hangs would otherwise hold a
/// sync, a merge or a person's button press for as long as the socket stays open.
pub fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap_or_default()
}

/// The stored app with its credentials decrypted for the moment they are used.
/// It never leaves this module's callers: the screen sees `provider`, `app_id`,
/// and `connected`, the runner sees a minted token.
pub struct StoredApp {
    pub app_id: String,
    pub private_key: String,
    /// GitHub's slug for the app, once `GET /app` has named it.
    pub slug: Option<String>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

/// Ten minutes is GitHub's ceiling for an app JWT; a token minted for a run is
/// used immediately, so being wrong about the clock is the only real risk.
const TOKEN_TTL_SECS: i64 = 600;

/// Parse either PEM form, because the screen accepts what the user copied out of
/// GitHub, and the two forms are one line apart.
fn parse_key(private_key: &str) -> Result<PrivateKey> {
    PrivateKey::from_pkcs1_pem(private_key)
        .or_else(|_| PrivateKey::from_pkcs8_pem(private_key))
        .map_err(|error| anyhow!("this is not an RSA private key in PEM form: {error}"))
}

/// Whether the stored key can still produce a signature. Parsing is not enough:
/// the honest answer comes from signing something, which is what a token would
/// have to do anyway.
pub fn can_sign(private_key: &str) -> bool {
    match parse_key(private_key) {
        Ok(key) => sign(SigningKey::new(key), b"hulahoop-connection-probe").is_ok(),
        Err(_) => false,
    }
}

fn sign(signing_key: SigningKey<Sha256>, message: &[u8]) -> Result<Signature> {
    signing_key
        .try_sign(message)
        .map_err(|error| anyhow!("the key could not sign: {error}"))
}

/// The bearer token a role uses to act as the app: a JWT whose `iss` is the app
/// id and whose signature only the app's key can make.
pub fn mint_token(app_id: &str, private_key: &str) -> Result<String> {
    if app_id.trim().is_empty() {
        bail!("a github app needs an app id to identify itself");
    }
    token_at(app_id, private_key, chrono::Utc::now().timestamp())
}

/// The token for the clock reading `now`, kept apart from the clock so a
/// fixed claim set can be compared with a recorded signature.
fn token_at(app_id: &str, private_key: &str, now: i64) -> Result<String> {
    let key = parse_key(private_key)?;
    let header = serde_json::json!({ "alg": "RS256", "typ": "JWT" });
    let claims = serde_json::json!({
        "iat": now - 60,
        "exp": now + TOKEN_TTL_SECS,
        "iss": app_id,
    });
    let signing_input = format!(
        "{}.{}",
        base64url(serde_json::to_vec(&header)?.as_slice()),
        base64url(serde_json::to_vec(&claims)?.as_slice())
    );
    let signature = sign(SigningKey::new(key), signing_input.as_bytes())
        .context("minting a github app token")?;
    Ok(format!(
        "{signing_input}.{}",
        base64url(&signature.to_bytes())
    ))
}

/// The app's own record, which is how the slug behind the bot login is learned.
///
/// Asking GitHub beats deriving it from the name: the slug is what the name became
/// after collisions, and only the slug makes a commit show up as `<slug>[bot]`.
pub async fn fetch_slug(http: &reqwest::Client, jwt: &str) -> Result<String> {
    let response = http
        .get(format!("{}/app", api_base()))
        .header("accept", "application/vnd.github+json")
        .header("user-agent", "hulahoop")
        .bearer_auth(jwt)
        .send()
        .await
        .context("asking github which app this key belongs to")?;
    let status = response.status();
    let body: serde_json::Value = response.json().await.unwrap_or(serde_json::Value::Null);
    if !status.is_success() {
        bail!(
            "github did not accept the app id and key together ({status}): {}",
            body["message"].as_str().unwrap_or("no reason given")
        );
    }
    body["slug"]
        .as_str()
        .map(str::to_string)
        .context("the app response carried no slug")
}

/// A repository the installed app can reach, as GitHub describes it. Enough to
/// attach it to a project without a local checkout.
#[derive(Debug, Clone, serde::Serialize, async_graphql::SimpleObject)]
pub struct GithubRepo {
    pub full_name: String,
    pub name: String,
    pub owner: String,
    pub private: bool,
    pub archived: bool,
    pub default_branch: String,
    pub clone_url: String,
}

/// Everything the installation can reach, in one listing.
///
/// `GET /installation/repositories` needs the app JWT: the installation token is
/// already narrowed to one repository, so it cannot answer this question. The
/// endpoint needs `Metadata: read`, which every app has whether it asks or not.
pub async fn list_repositories(http: &reqwest::Client, jwt: &str) -> Result<Vec<GithubRepo>> {
    // A JWT can read the app, its installations and nothing else: the repository
    // list hangs off an installation token. So: installations, then their repos.
    let installations = installation_ids(http, jwt).await?;
    if installations.is_empty() {
        bail!(
            "the GitHub app is not installed anywhere yet, so it can reach no repositories. Install it on the account or organisation that holds them (Settings → GitHub Apps → Install)."
        );
    }
    let mut out: Vec<GithubRepo> = Vec::new();
    let mut seen = BTreeSet::new();
    for installation in installations {
        let token = installation_token_by_id(http, jwt, installation).await?;
        for page in 1..=20 {
            let response = http
                .get(format!("{}/installation/repositories", api_base()))
                .query(&[("per_page", "100"), ("page", &page.to_string())])
                .header("accept", "application/vnd.github+json")
                .header("user-agent", "hulahoop")
                .bearer_auth(&token)
                .send()
                .await
                .context("asking github which repositories the installation can reach")?;
            let status = response.status();
            let body: serde_json::Value = response.json().await.unwrap_or(serde_json::Value::Null);
            if !status.is_success() {
                bail!(
                    "github would not list the installation's repositories ({status}): {}",
                    body["message"].as_str().unwrap_or("no reason given")
                );
            }
            let batch = body["repositories"].as_array().cloned().unwrap_or_default();
            let count = batch.len();
            for entry in batch {
                let full_name = entry["full_name"].as_str().unwrap_or_default().to_string();
                if full_name.is_empty() || !seen.insert(full_name.clone()) {
                    continue;
                }
                out.push(GithubRepo {
                    full_name,
                    name: entry["name"].as_str().unwrap_or_default().to_string(),
                    owner: entry["owner"]["login"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string(),
                    private: entry["private"].as_bool().unwrap_or(false),
                    archived: entry["archived"].as_bool().unwrap_or(false),
                    default_branch: entry["default_branch"]
                        .as_str()
                        .unwrap_or("main")
                        .to_string(),
                    clone_url: entry["clone_url"].as_str().unwrap_or_default().to_string(),
                });
            }
            if count < 100 {
                break;
            }
        }
    }
    out.sort_by(|a, b| a.full_name.cmp(&b.full_name));
    Ok(out)
}

/// The installations this app has. One per account or organisation it was installed
/// on, which is why a repository list has to be assembled from several tokens.
pub async fn installation_ids(http: &reqwest::Client, jwt: &str) -> Result<Vec<i64>> {
    let mut ids = Vec::new();
    for page in 1..=10 {
        let response = http
            .get(format!("{}/app/installations", api_base()))
            .query(&[("per_page", "100"), ("page", &page.to_string())])
            .header("accept", "application/vnd.github+json")
            .header("user-agent", "hulahoop")
            .bearer_auth(jwt)
            .send()
            .await
            .context("asking github where this app is installed")?;
        let status = response.status();
        let body: serde_json::Value = response.json().await.unwrap_or(serde_json::Value::Null);
        if !status.is_success() {
            bail!(
                "github would not list the app's installations ({status}): {}",
                body["message"].as_str().unwrap_or("no reason given")
            );
        }
        let batch = body.as_array().cloned().unwrap_or_default();
        let count = batch.len();
        for entry in batch {
            if let Some(id) = entry["id"].as_i64() {
                ids.push(id);
            }
        }
        if count < 100 {
            break;
        }
    }
    Ok(ids)
}

/// One permission Hulahoop needs from the app, and why.
#[derive(Debug)]
pub struct Needed {
    /// GitHub's key in an installation's `permissions`.
    pub key: &'static str,
    /// As GitHub's settings page names it.
    pub name: &'static str,
    /// `read` or `write`.
    pub level: &'static str,
    /// The feature it serves, one short phrase.
    pub serves: &'static str,
}

const fn needed(
    key: &'static str,
    name: &'static str,
    level: &'static str,
    serves: &'static str,
) -> Needed {
    Needed {
        key,
        name,
        level,
        serves,
    }
}

/// Everything Hulahoop needs from the app. The agent token asks for the read
/// permissions at the bottom, and GitHub refuses the whole token without them.
pub const NEEDED: [Needed; 8] = [
    needed(
        "contents",
        "Contents",
        "write",
        "Pushing a task's branch and landing a merge",
    ),
    needed(
        "pull_requests",
        "Pull requests",
        "write",
        "Opening and updating pull requests, and posting the reviewer's verdict",
    ),
    needed(
        "workflows",
        "Workflows",
        "write",
        "Pushing a branch that changes a file under .github/workflows",
    ),
    needed(
        "checks",
        "Checks",
        "read",
        "Watching a pull request's checks",
    ),
    needed(
        "security_events",
        "Code scanning alerts",
        "read",
        "Agents reading code scanning alerts",
    ),
    needed(
        "statuses",
        "Commit statuses",
        "read",
        "Agents reading commit statuses",
    ),
    needed(
        "issues",
        "Issues",
        "read",
        "Agents reading issues and pull request comments",
    ),
    needed(
        "actions",
        "Actions",
        "read",
        "Agents reading workflow runs and their logs",
    ),
];

/// One needed permission against what an installation grants.
#[derive(Debug, Clone, serde::Serialize, async_graphql::SimpleObject)]
pub struct GithubPermission {
    pub key: String,
    pub name: String,
    pub needed: String,
    pub granted: Option<String>,
    pub ok: bool,
    pub serves: String,
}

/// One installation of the app, with what it grants against [`NEEDED`].
#[derive(Debug, Clone, serde::Serialize, async_graphql::SimpleObject)]
pub struct GithubInstallation {
    /// GitHub's numeric id as a string: it can outgrow GraphQL's `Int`.
    pub id: String,
    pub account: String,
    pub account_type: String,
    pub all_repositories: bool,
    pub suspended: bool,
    pub permissions: Vec<GithubPermission>,
}

/// How much a permission level allows: none < read < write < admin.
fn level_rank(level: &str) -> u8 {
    match level {
        "read" => 1,
        "write" => 2,
        "admin" => 3,
        _ => 0,
    }
}

/// One installation's grants against [`NEEDED`], in table order.
pub fn check_permissions(granted: &serde_json::Value) -> Vec<GithubPermission> {
    NEEDED
        .iter()
        .map(|need| {
            let level = granted[need.key].as_str().map(str::to_string);
            let ok = level_rank(level.as_deref().unwrap_or("")) >= level_rank(need.level);
            GithubPermission {
                key: need.key.to_string(),
                name: need.name.to_string(),
                needed: need.level.to_string(),
                granted: level,
                ok,
                serves: need.serves.to_string(),
            }
        })
        .collect()
}

fn installation_from(entry: &serde_json::Value) -> GithubInstallation {
    let id = match &entry["id"] {
        serde_json::Value::Number(n) => n.to_string(),
        other => other.as_str().unwrap_or_default().to_string(),
    };
    GithubInstallation {
        id,
        account: entry["account"]["login"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        account_type: entry["account"]["type"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        all_repositories: entry["repository_selection"].as_str() == Some("all"),
        suspended: !entry["suspended_at"].is_null(),
        permissions: check_permissions(&entry["permissions"]),
    }
}

/// The app's installations with their grants, from `GET {base}/app/installations`.
pub async fn installations_at(
    http: &reqwest::Client,
    base: &str,
    jwt: &str,
) -> Result<Vec<GithubInstallation>> {
    let mut out = Vec::new();
    for page in 1..=10 {
        let response = http
            .get(format!("{base}/app/installations"))
            .query(&[("per_page", "100"), ("page", &page.to_string())])
            .header("accept", "application/vnd.github+json")
            .header("user-agent", "hulahoop")
            .bearer_auth(jwt)
            .send()
            .await
            .context("asking github where this app is installed")?;
        let status = response.status();
        let body: serde_json::Value = response.json().await.unwrap_or(serde_json::Value::Null);
        if !status.is_success() {
            bail!(
                "github would not list the app's installations ({status}): {}",
                body["message"].as_str().unwrap_or("no reason given")
            );
        }
        let batch = body.as_array().cloned().unwrap_or_default();
        out.extend(batch.iter().map(installation_from));
        if batch.len() < 100 {
            break;
        }
    }
    Ok(out)
}

fn needed_by_key(key: &str) -> Option<&'static Needed> {
    NEEDED.iter().find(|n| n.key == key)
}

/// The word between the last two backticks before `` ` permission``, as in
/// GitHub's ``without `workflows` permission``.
fn backticked_permission(error: &str) -> Option<&str> {
    let end = error.find("` permission")?;
    let start = error[..end].rfind('`')? + 1;
    Some(&error[start..end])
}

/// The needed permission a job's error text says is missing, if any.
pub fn missing_permission(error: &str) -> Option<&'static Needed> {
    if let Some(word) = backticked_permission(error) {
        return needed_by_key(word);
    }
    if error.contains("Resource not accessible by integration") {
        const PULL_REQUESTS: [&str; 3] = [
            "github refused the pull request",
            "github refused the review",
            "github refused the verdict comment",
        ];
        if PULL_REQUESTS.iter().any(|prefix| error.contains(prefix)) {
            return needed_by_key("pull_requests");
        }
        if error.contains("github refused the check runs") {
            return needed_by_key("checks");
        }
    }
    if error.contains("Permission to ") && error.contains(" denied to ") {
        return needed_by_key("contents");
    }
    None
}

pub async fn installation_token_by_id(
    http: &reqwest::Client,
    jwt: &str,
    installation: i64,
) -> Result<String> {
    let response = http
        .post(format!(
            "{}/app/installations/{installation}/access_tokens",
            api_base()
        ))
        .header("accept", "application/vnd.github+json")
        .header("user-agent", "hulahoop")
        .bearer_auth(jwt)
        .send()
        .await
        .context("minting an installation token")?;
    let status = response.status();
    let body: serde_json::Value = response.json().await.unwrap_or(serde_json::Value::Null);
    if !status.is_success() {
        bail!(
            "github would not mint a token for installation {installation} ({status}): {}",
            body["message"].as_str().unwrap_or("no reason given")
        );
    }
    body["token"]
        .as_str()
        .map(str::to_string)
        .context("the token response carried no token")
}

/// `owner/repo` out of a remote URL, so a run can ask for a token scoped to it.
pub fn split_remote(remote: &str) -> Option<(String, String)> {
    let trimmed = remote.trim().trim_end_matches('/').trim_end_matches(".git");
    let path = trimmed
        .strip_prefix("git@github.com:")
        .or_else(|| trimmed.strip_prefix("https://github.com/"))
        .or_else(|| trimmed.strip_prefix("ssh://git@github.com/"))?;
    let mut parts = path.splitn(2, '/');
    let owner = parts.next()?.to_string();
    let name = parts.next()?.to_string();
    if owner.is_empty() || name.is_empty() {
        return None;
    }
    Some((owner, name))
}

/// What an installation token may do. It is always limited to one repository;
/// `permissions` narrows it further, and `Null` keeps the installation's own.
#[derive(Debug, Clone)]
pub struct TokenScope {
    pub permissions: serde_json::Value,
}

impl TokenScope {
    /// What the runner clones, fetches and pushes with.
    pub fn clone() -> Self {
        Self {
            permissions: serde_json::json!({"contents": "write", "metadata": "read"}),
        }
    }

    /// One repository, with whatever the installation grants on it.
    pub fn repository() -> Self {
        Self {
            permissions: serde_json::Value::Null,
        }
    }

    fn body(&self, repo: &str) -> serde_json::Value {
        let mut body = serde_json::json!({ "repositories": [repo] });
        if !self.permissions.is_null() {
            body["permissions"] = self.permissions.clone();
        }
        body
    }
}

/// A token for one repository, with `scope`'s permissions. Narrowed on purpose:
/// a token that reaches every repository the app was installed on is a token
/// worth leaking.
pub async fn installation_token(
    http: &reqwest::Client,
    jwt: &str,
    owner: &str,
    repo: &str,
    scope: &TokenScope,
) -> Result<String> {
    installation_token_at(http, &api_base(), jwt, owner, repo, scope).await
}

/// [`installation_token`] against an explicit API base, so a caller that was
/// given its GitHub (the engine, a test) never falls back to the environment.
pub async fn installation_token_at(
    http: &reqwest::Client,
    base: &str,
    jwt: &str,
    owner: &str,
    repo: &str,
    scope: &TokenScope,
) -> Result<String> {
    mint_for_repository(http, base, jwt, owner, repo, Some(scope.body(repo))).await
}

/// What an agent may do with GitHub: read, never write. Checks, pull requests
/// and code scanning are the need; writing contents stays with the runner.
const AGENT_PERMISSIONS: [&str; 8] = [
    "metadata",
    "contents",
    "pull_requests",
    "checks",
    "statuses",
    "issues",
    "security_events",
    "actions",
];

/// A read-only token for one repository, for the agent's `GITHUB_TOKEN`. GitHub
/// enforces the scope, so the request names it; a refusal (the app lacks one of
/// the read permissions) is an error, never a broader retry.
pub async fn agent_token_at(
    http: &reqwest::Client,
    base: &str,
    jwt: &str,
    owner: &str,
    repo: &str,
) -> Result<String> {
    let permissions: serde_json::Map<String, serde_json::Value> = AGENT_PERMISSIONS
        .iter()
        .map(|name| ((*name).to_string(), serde_json::json!("read")))
        .collect();
    let scope = serde_json::json!({ "repositories": [repo], "permissions": permissions });
    mint_for_repository(http, base, jwt, owner, repo, Some(scope)).await
}

/// Finds the installation covering `owner/repo` and asks for an access token,
/// with `scope` as the request body (none: the installation's full grant).
async fn mint_for_repository(
    http: &reqwest::Client,
    base: &str,
    jwt: &str,
    owner: &str,
    repo: &str,
    scope: Option<serde_json::Value>,
) -> Result<String> {
    let base = base.trim_end_matches('/');
    let response = http
        .get(format!("{base}/repos/{owner}/{repo}/installation"))
        .header("accept", "application/vnd.github+json")
        .header("user-agent", "hulahoop")
        .bearer_auth(jwt)
        .send()
        .await
        .context("asking github for the installation that covers this repository")?;
    let status = response.status();
    let body: serde_json::Value = response.json().await.unwrap_or(serde_json::Value::Null);
    if !status.is_success() {
        bail!(
            "github has no installation covering {owner}/{repo} ({status}): {}",
            body["message"].as_str().unwrap_or("no reason given")
        );
    }
    let installation = body["id"]
        .as_i64()
        .context("the installation response carried no id")?;
    let mut request = http
        .post(format!(
            "{base}/app/installations/{installation}/access_tokens"
        ))
        .header("accept", "application/vnd.github+json")
        .header("user-agent", "hulahoop")
        .bearer_auth(jwt);
    if let Some(scope) = scope {
        request = request.json(&scope);
    }
    let response = request
        .send()
        .await
        .context("minting an installation token")?;
    let status = response.status();
    let body: serde_json::Value = response.json().await.unwrap_or(serde_json::Value::Null);
    if !status.is_success() {
        bail!(
            "github would not mint a token for {owner}/{repo} ({status}): {}",
            body["message"].as_str().unwrap_or("no reason given")
        );
    }
    body["token"]
        .as_str()
        .map(str::to_string)
        .context("the token response carried no token")
}

/// base64url without padding, which is what a JWT segment is.
fn base64url(input: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[(triple >> 18) as usize & 0x3f] as char);
        out.push(ALPHABET[(triple >> 12) as usize & 0x3f] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[(triple >> 6) as usize & 0x3f] as char);
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[triple as usize & 0x3f] as char);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rsa::pkcs8::{EncodePrivateKey, LineEnding};

    const KEY: &str = include_str!("../tests/fixtures/github_app_key.pem");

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
            let result =
                agent_token_at(&reqwest::Client::new(), &base, "jwt", "acme", "widgets").await;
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
}

/// What GitHub says about a pull request's merge.
#[derive(Debug, Clone)]
pub struct MergeState {
    pub merged: bool,
    pub merge_commit_sha: Option<String>,
    pub merged_at: Option<String>,
    pub state: String,
}

/// The pull request's own account of whether it was merged, and into what.
///
/// The revision a merge produced is a fact GitHub holds; asking the person who
/// pressed the button to paste it back invites a typo and a record that lies.
pub async fn pull_request(
    http: &reqwest::Client,
    token: &str,
    owner: &str,
    repo: &str,
    number: i64,
) -> Result<MergeState> {
    let response = http
        .get(format!(
            "{}/repos/{owner}/{repo}/pulls/{number}",
            api_base()
        ))
        .header("accept", "application/vnd.github+json")
        .header("user-agent", "hulahoop")
        .bearer_auth(token)
        .send()
        .await
        .with_context(|| format!("asking github about {owner}/{repo}#{number}"))?;
    let status = response.status();
    let body: serde_json::Value = response.json().await.unwrap_or(serde_json::Value::Null);
    if !status.is_success() {
        bail!(
            "github would not describe {owner}/{repo}#{number} ({status}): {}",
            body["message"].as_str().unwrap_or("no reason given")
        );
    }
    Ok(MergeState {
        merged: body["merged"].as_bool().unwrap_or(false),
        merge_commit_sha: body["merge_commit_sha"]
            .as_str()
            .filter(|sha| sha.len() >= 7)
            .map(str::to_string),
        merged_at: body["merged_at"].as_str().map(str::to_string),
        state: body["state"].as_str().unwrap_or("unknown").to_string(),
    })
}

/// A REST client bound to one token and one API base. Every call answers with
/// GitHub's JSON, or with an error that carries GitHub's own reason, because the
/// person pressing Merge needs to read why GitHub refused, not that it did.
///
/// The token never appears in an error: only the method, the path and GitHub's
/// message do.
#[derive(Clone)]
pub struct Github {
    http: reqwest::Client,
    base: String,
    token: String,
}

/// The full address of `path`: a path under the base, or an address of its own.
fn endpoint(base: &str, path: &str) -> String {
    if path.starts_with("http") {
        path.to_string()
    } else {
        format!("{base}{path}")
    }
}

/// Where GraphQL lives for a REST base: GitHub Enterprise serves REST under
/// `/api/v3` and GraphQL beside it at `/api/graphql`.
fn graphql_url(base: &str) -> String {
    match base.strip_suffix("/api/v3") {
        Some(root) => format!("{root}/api/graphql"),
        None => format!("{base}/graphql"),
    }
}

/// Why a call to GitHub failed, kept typed so callers can tell a pull request
/// that is gone (404/410) from one GitHub would not show right now, and a rate
/// limit from everything else. `Display` is the message a person reads.
#[derive(Debug, Clone)]
pub struct GithubError {
    /// The HTTP status, or `None` when GitHub could not be reached at all.
    pub status: Option<u16>,
    pub message: String,
    /// When GitHub said to stop asking: the moment the limit lifts.
    pub rate_limited_until: Option<chrono::DateTime<chrono::Utc>>,
}

impl Display for GithubError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl error::Error for GithubError {}

impl GithubError {
    /// The typed error behind an `anyhow` chain, if GitHub produced it.
    pub fn of(error: &anyhow::Error) -> Option<&GithubError> {
        error
            .chain()
            .find_map(|cause| cause.downcast_ref::<GithubError>())
    }

    /// GitHub says the thing is not there (any more), as opposed to an outage,
    /// a timeout or a rate limit.
    pub fn is_gone(error: &anyhow::Error) -> bool {
        matches!(Self::of(error).and_then(|e| e.status), Some(404 | 410))
    }

    /// GitHub would not show this to the caller: the token cannot see it.
    pub fn is_denied(error: &anyhow::Error) -> bool {
        matches!(
            Self::of(error).and_then(|e| e.status),
            Some(401 | 403 | 404)
        ) && Self::rate_limit(error).is_none()
    }

    pub fn rate_limit(error: &anyhow::Error) -> Option<chrono::DateTime<chrono::Utc>> {
        Self::of(error).and_then(|e| e.rate_limited_until)
    }
}

/// When a refusal is a rate limit, the moment it lifts. GitHub signals a
/// secondary limit with `retry-after` and a primary one with
/// `x-ratelimit-remaining: 0` plus the reset time in epoch seconds.
fn rate_limited_until(
    status: reqwest::StatusCode,
    headers: &HeaderMap,
) -> Option<chrono::DateTime<chrono::Utc>> {
    if status != reqwest::StatusCode::FORBIDDEN && status != reqwest::StatusCode::TOO_MANY_REQUESTS
    {
        return None;
    }
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::trim)
    };
    if let Some(seconds) = header("retry-after").and_then(|v| v.parse::<i64>().ok()) {
        return Some(chrono::Utc::now() + chrono::Duration::seconds(seconds.max(1)));
    }
    if header("x-ratelimit-remaining") == Some("0") {
        let reset = header("x-ratelimit-reset")
            .and_then(|v| v.parse::<i64>().ok())
            .and_then(|epoch| chrono::DateTime::from_timestamp(epoch, 0));
        return Some(reset.unwrap_or_else(|| chrono::Utc::now() + chrono::Duration::minutes(1)));
    }
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Some(chrono::Utc::now() + chrono::Duration::minutes(1));
    }
    None
}

/// Pages of 100 are GitHub's ceiling; thirty of them is GitHub's own cap on the
/// files of one pull request, so no listing here needs more.
const PAGE_SIZE: usize = 100;
const MAX_PAGES: usize = 30;

impl Github {
    pub fn new(base: &str, token: &str) -> Self {
        Self {
            http: http_client(),
            base: base.trim_end_matches('/').to_string(),
            token: token.to_string(),
        }
    }

    async fn send(
        &self,
        method: reqwest::Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<&serde_json::Value>,
    ) -> Result<serde_json::Value> {
        let mut request = self
            .http
            .request(method.clone(), endpoint(&self.base, path))
            .query(query)
            .header("accept", "application/vnd.github+json")
            .header("x-github-api-version", "2022-11-28")
            .header("user-agent", "hulahoop")
            .bearer_auth(&self.token);
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = request.send().await.map_err(|error| {
            anyhow!(GithubError {
                status: None,
                message: format!(
                    "GitHub could not be reached ({method} {path}): {}",
                    error.without_url()
                ),
                rate_limited_until: None,
            })
        })?;
        let status = response.status();
        let limited = rate_limited_until(status, response.headers());
        let text = response.text().await.unwrap_or_default();
        let value: serde_json::Value = if text.trim().is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::from_str(&text).unwrap_or(serde_json::Value::Null)
        };
        if !status.is_success() {
            return Err(anyhow!(GithubError {
                status: Some(status.as_u16()),
                message: format!(
                    "GitHub refused {method} {path} ({status}): {}",
                    reason(&value)
                ),
                rate_limited_until: limited,
            }));
        }
        Ok(value)
    }

    async fn get(&self, path: &str, query: &[(&str, String)]) -> Result<serde_json::Value> {
        self.send(reqwest::Method::GET, path, query, None).await
    }

    /// Every page of a listing, up to GitHub's own cap. `key` names the array in
    /// an envelope (`check_runs`); `None` means the response is the array.
    async fn list(
        &self,
        path: &str,
        query: &[(&str, String)],
        key: Option<&str>,
        max_pages: usize,
    ) -> Result<Vec<serde_json::Value>> {
        let mut out = Vec::new();
        for page in 1..=max_pages {
            let mut paged = query.to_vec();
            paged.push(("per_page", PAGE_SIZE.to_string()));
            paged.push(("page", page.to_string()));
            let body = self.get(path, &paged).await?;
            let batch = match key {
                Some(key) => body[key].as_array().cloned().unwrap_or_default(),
                None => body.as_array().cloned().unwrap_or_default(),
            };
            let count = batch.len();
            out.extend(batch);
            if count < PAGE_SIZE {
                break;
            }
        }
        Ok(out)
    }

    /// Who the token belongs to.
    pub async fn user(&self) -> Result<serde_json::Value> {
        self.get("/user", &[]).await
    }

    /// The repository as this token sees it: `permissions` says what the person
    /// may do, `allow_*_merge` which merge methods the repository accepts.
    pub async fn repo(&self, owner: &str, repo: &str) -> Result<serde_json::Value> {
        self.get(&format!("/repos/{owner}/{repo}"), &[]).await
    }

    /// One page of pull requests, newest update first.
    pub async fn pulls_page(
        &self,
        owner: &str,
        repo: &str,
        state: &str,
        page: usize,
    ) -> Result<Vec<serde_json::Value>> {
        let body = self
            .get(
                &format!("/repos/{owner}/{repo}/pulls"),
                &[
                    ("state", state.to_string()),
                    ("sort", "updated".to_string()),
                    ("direction", "desc".to_string()),
                    ("per_page", PAGE_SIZE.to_string()),
                    ("page", page.to_string()),
                ],
            )
            .await?;
        Ok(body.as_array().cloned().unwrap_or_default())
    }

    /// Every open pull request, however many pages that takes (up to the cap).
    pub async fn open_pulls(&self, owner: &str, repo: &str) -> Result<Vec<serde_json::Value>> {
        self.list(
            &format!("/repos/{owner}/{repo}/pulls"),
            &[
                ("state", "open".to_string()),
                ("sort", "updated".to_string()),
                ("direction", "desc".to_string()),
            ],
            None,
            MAX_PAGES,
        )
        .await
    }

    /// Whether the token may list pull requests at all. A fine-grained token can
    /// see a repository and still have no access to its pull requests, so this is
    /// asked separately, with the smallest page GitHub serves.
    pub async fn can_list_pulls(&self, owner: &str, repo: &str) -> Result<()> {
        self.get(
            &format!("/repos/{owner}/{repo}/pulls"),
            &[("per_page", "1".to_string())],
        )
        .await
        .map(|_| ())
    }

    pub async fn pull(&self, owner: &str, repo: &str, number: i64) -> Result<serde_json::Value> {
        self.get(&format!("/repos/{owner}/{repo}/pulls/{number}"), &[])
            .await
    }

    /// The changed files with their unified hunks. GitHub leaves `patch` out for
    /// binary files and very large ones.
    pub async fn pull_files(
        &self,
        owner: &str,
        repo: &str,
        number: i64,
    ) -> Result<Vec<serde_json::Value>> {
        self.list(
            &format!("/repos/{owner}/{repo}/pulls/{number}/files"),
            &[],
            None,
            MAX_PAGES,
        )
        .await
    }

    /// Submitted reviews, oldest first.
    pub async fn reviews(
        &self,
        owner: &str,
        repo: &str,
        number: i64,
    ) -> Result<Vec<serde_json::Value>> {
        self.list(
            &format!("/repos/{owner}/{repo}/pulls/{number}/reviews"),
            &[],
            None,
            10,
        )
        .await
    }

    /// Line comments on the diff, oldest first.
    pub async fn review_comments(
        &self,
        owner: &str,
        repo: &str,
        number: i64,
    ) -> Result<Vec<serde_json::Value>> {
        self.list(
            &format!("/repos/{owner}/{repo}/pulls/{number}/comments"),
            &[],
            None,
            10,
        )
        .await
    }

    /// The people still asked to review: `{ users: [...], teams: [...] }`.
    pub async fn requested_reviewers(
        &self,
        owner: &str,
        repo: &str,
        number: i64,
    ) -> Result<serde_json::Value> {
        self.get(
            &format!("/repos/{owner}/{repo}/pulls/{number}/requested_reviewers"),
            &[],
        )
        .await
    }

    /// Asks these people to review the pull request again.
    pub async fn request_reviewers(
        &self,
        owner: &str,
        repo: &str,
        number: i64,
        logins: &[String],
    ) -> Result<()> {
        self.send(
            reqwest::Method::POST,
            &format!("/repos/{owner}/{repo}/pulls/{number}/requested_reviewers"),
            &[],
            Some(&serde_json::json!({ "reviewers": logins })),
        )
        .await?;
        Ok(())
    }

    /// The check runs reported against a commit.
    pub async fn check_runs(
        &self,
        owner: &str,
        repo: &str,
        sha: &str,
    ) -> Result<Vec<serde_json::Value>> {
        self.list(
            &format!("/repos/{owner}/{repo}/commits/{sha}/check-runs"),
            &[],
            Some("check_runs"),
            5,
        )
        .await
    }

    /// What a check run reported line by line, such as a code scanning rule and
    /// its message.
    pub async fn check_run_annotations(
        &self,
        owner: &str,
        repo: &str,
        check_run_id: i64,
    ) -> Result<Vec<serde_json::Value>> {
        self.list(
            &format!("/repos/{owner}/{repo}/check-runs/{check_run_id}/annotations"),
            &[],
            None,
            2,
        )
        .await
    }

    /// The pull request's review threads with their comments, resolved or not.
    /// REST has no resolved flag, so this goes through GraphQL.
    pub async fn review_threads(
        &self,
        owner: &str,
        repo: &str,
        number: i64,
    ) -> Result<Vec<serde_json::Value>> {
        const QUERY: &str = "query($owner: String!, $name: String!, $number: Int!) { \
            repository(owner: $owner, name: $name) { pullRequest(number: $number) { \
            reviewThreads(first: 100) { nodes { isResolved isOutdated comments(first: 20) { \
            nodes { author { login } body path line originalLine url } } } } } } }";
        let body = serde_json::json!({
            "query": QUERY,
            "variables": { "owner": owner, "name": repo, "number": number },
        });
        let answer = self
            .send(
                reqwest::Method::POST,
                &graphql_url(&self.base),
                &[],
                Some(&body),
            )
            .await?;
        if let Some(errors) = answer["errors"].as_array().filter(|e| !e.is_empty()) {
            bail!(
                "GitHub GraphQL refused the review threads: {}",
                errors[0]["message"]
            );
        }
        Ok(
            answer["data"]["repository"]["pullRequest"]["reviewThreads"]["nodes"]
                .as_array()
                .cloned()
                .unwrap_or_default(),
        )
    }

    /// The older commit-status API, folded into one state by GitHub. A commit
    /// nobody reported on answers `pending` with no statuses at all.
    pub async fn combined_status(
        &self,
        owner: &str,
        repo: &str,
        sha: &str,
    ) -> Result<serde_json::Value> {
        self.get(
            &format!("/repos/{owner}/{repo}/commits/{sha}/status"),
            &[("per_page", PAGE_SIZE.to_string())],
        )
        .await
    }

    /// Submits a review with its line comments in one call, so GitHub shows
    /// them together and nothing is half-sent.
    pub async fn create_review(
        &self,
        owner: &str,
        repo: &str,
        number: i64,
        event: &str,
        body: Option<&str>,
        comments: &[serde_json::Value],
    ) -> Result<serde_json::Value> {
        let mut payload = serde_json::json!({ "event": event, "comments": comments });
        if let Some(body) = body.filter(|b| !b.trim().is_empty()) {
            payload["body"] = serde_json::Value::String(body.to_string());
        }
        self.send(
            reqwest::Method::POST,
            &format!("/repos/{owner}/{repo}/pulls/{number}/reviews"),
            &[],
            Some(&payload),
        )
        .await
    }

    /// Merges on GitHub. `method` is `merge`, `squash` or `rebase`. `sha` pins
    /// the merge to the head the person reviewed: GitHub answers 409 instead of
    /// merging commits pushed after they looked.
    pub async fn merge(
        &self,
        owner: &str,
        repo: &str,
        number: i64,
        method: &str,
        sha: &str,
    ) -> Result<serde_json::Value> {
        self.send(
            reqwest::Method::PUT,
            &format!("/repos/{owner}/{repo}/pulls/{number}/merge"),
            &[],
            Some(&serde_json::json!({ "merge_method": method, "sha": sha })),
        )
        .await
    }

    /// Whether a branch is still on GitHub. The exact-match ref endpoint
    /// answers 404 once it is gone.
    pub async fn branch_exists(&self, owner: &str, repo: &str, branch: &str) -> Result<bool> {
        match self
            .get(
                &format!("/repos/{owner}/{repo}/git/ref/heads/{branch}"),
                &[],
            )
            .await
        {
            Ok(_) => Ok(true),
            Err(error) if GithubError::of(&error).and_then(|e| e.status) == Some(404) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Deletes a branch, as GitHub's own button does after a merge.
    pub async fn delete_branch(&self, owner: &str, repo: &str, branch: &str) -> Result<()> {
        self.send(
            reqwest::Method::DELETE,
            &format!("/repos/{owner}/{repo}/git/refs/heads/{branch}"),
            &[],
            None,
        )
        .await?;
        Ok(())
    }
}

/// GitHub's reason for a refusal: its `message`, plus the detail of each entry
/// in `errors` when it gave any.
fn reason(body: &serde_json::Value) -> String {
    let message = body["message"]
        .as_str()
        .unwrap_or("no reason given")
        .to_string();
    let details: Vec<String> = body["errors"]
        .as_array()
        .map(|errors| {
            errors
                .iter()
                .filter_map(|error| {
                    error
                        .as_str()
                        .map(str::to_string)
                        .or_else(|| error["message"].as_str().map(str::to_string))
                })
                .collect()
        })
        .unwrap_or_default();
    if details.is_empty() {
        message
    } else {
        format!("{message}: {}", details.join("; "))
    }
}

#[cfg(test)]
mod scoped_token_tests {
    use super::*;
    use axum::{
        extract::{Path, State},
        http::{HeaderMap, StatusCode},
        routing::{get, post, put},
        Json, Router,
    };
    use std::sync::{Arc, Mutex};
    use tokio::net::TcpListener;

    /// Records every `access_tokens` body and refuses writes a token's scope
    /// does not allow, the way GitHub does.
    #[derive(Default)]
    struct Mint {
        bodies: Mutex<Vec<serde_json::Value>>,
    }

    async fn installation() -> Json<serde_json::Value> {
        Json(serde_json::json!({"id": 7}))
    }

    async fn mint(
        State(mint): State<Arc<Mint>>,
        Path(_id): Path<i64>,
        body: Option<Json<serde_json::Value>>,
    ) -> Json<serde_json::Value> {
        let body = body.map(|b| b.0).unwrap_or(serde_json::Value::Null);
        let mut bodies = mint.bodies.lock().unwrap();
        bodies.push(body);
        Json(serde_json::json!({"token": format!("tok-{}", bodies.len() - 1)}))
    }

    async fn write_contents(
        State(mint): State<Arc<Mint>>,
        Path((_owner, repo, _path)): Path<(String, String, String)>,
        headers: HeaderMap,
    ) -> StatusCode {
        let auth = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        let Some(index) = auth
            .strip_prefix("Bearer tok-")
            .or_else(|| auth.strip_prefix("token tok-"))
            .and_then(|n| n.parse::<usize>().ok())
        else {
            return StatusCode::UNAUTHORIZED;
        };
        let bodies = mint.bodies.lock().unwrap();
        let scope = &bodies[index];
        let repos = scope["repositories"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        if !repos.iter().any(|r| r == repo.as_str()) {
            return StatusCode::NOT_FOUND;
        }
        if scope["permissions"]["contents"] != "write" {
            return StatusCode::FORBIDDEN;
        }
        StatusCode::OK
    }

    async fn serve_fake() -> (String, Arc<Mint>) {
        let mint_state = Arc::new(Mint::default());
        let app = Router::new()
            .route("/repos/{owner}/{repo}/installation", get(installation))
            .route("/app/installations/{id}/access_tokens", post(mint))
            .route("/repos/{owner}/{repo}/contents/{path}", put(write_contents))
            .with_state(mint_state.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (base, mint_state)
    }

    fn read_scope() -> TokenScope {
        TokenScope {
            permissions: serde_json::json!({
                "contents": "read", "metadata": "read", "pull_requests": "read"
            }),
        }
    }

    fn write_scope() -> TokenScope {
        TokenScope {
            permissions: serde_json::json!({"contents": "write", "metadata": "read"}),
        }
    }

    #[tokio::test]
    async fn a_run_token_is_requested_for_one_repository_with_three_read_permissions() {
        let (base, mint) = serve_fake().await;
        installation_token_at(
            &reqwest::Client::new(),
            &base,
            "jwt",
            "acme",
            "widgets",
            &read_scope(),
        )
        .await
        .unwrap();
        let bodies = mint.bodies.lock().unwrap();
        assert_eq!(
            bodies[0],
            serde_json::json!({
                "repositories": ["widgets"],
                "permissions": {"contents": "read", "metadata": "read", "pull_requests": "read"}
            })
        );
    }

    #[tokio::test]
    async fn a_clone_token_is_requested_for_one_repository_with_contents_write() {
        let (base, mint) = serve_fake().await;
        installation_token_at(
            &reqwest::Client::new(),
            &base,
            "jwt",
            "acme",
            "widgets",
            &write_scope(),
        )
        .await
        .unwrap();
        let bodies = mint.bodies.lock().unwrap();
        assert_eq!(
            bodies[0],
            serde_json::json!({
                "repositories": ["widgets"],
                "permissions": {"contents": "write", "metadata": "read"}
            })
        );
    }

    #[tokio::test]
    async fn a_token_minted_for_the_task_repo_cannot_write_to_another_repo() {
        let (base, _mint) = serve_fake().await;
        let http = reqwest::Client::new();
        let token = installation_token_at(&http, &base, "jwt", "acme", "widgets", &write_scope())
            .await
            .unwrap();
        let push = |repo: &'static str| {
            http.put(format!("{base}/repos/acme/{repo}/contents/f"))
                .bearer_auth(&token)
                .send()
        };
        assert!(push("widgets").await.unwrap().status().is_success());
        assert!(!push("other").await.unwrap().status().is_success());
    }

    #[tokio::test]
    async fn a_run_token_cannot_push_even_to_the_task_repo() {
        let (base, _mint) = serve_fake().await;
        let http = reqwest::Client::new();
        let token = installation_token_at(&http, &base, "jwt", "acme", "widgets", &read_scope())
            .await
            .unwrap();
        let status = http
            .put(format!("{base}/repos/acme/widgets/contents/f"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .status();
        assert!(
            !status.is_success(),
            "a read-only run token pushed: {status}"
        );
    }
}

#[cfg(test)]
mod installation_tests {
    use super::*;
    use axum::http::StatusCode;
    use axum::{extract::State, http::HeaderMap, routing::get, Json, Router};
    use std::sync::{Arc, Mutex};
    use tokio::net::TcpListener;

    /// What the fake answers on `/app/installations`, and the authorization
    /// headers it was asked with.
    struct Listing {
        status: u16,
        body: serde_json::Value,
        auth: Mutex<Vec<String>>,
    }

    async fn installations(
        State(listing): State<Arc<Listing>>,
        headers: HeaderMap,
    ) -> (StatusCode, Json<serde_json::Value>) {
        let auth = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        listing.auth.lock().unwrap().push(auth);
        (
            StatusCode::from_u16(listing.status).unwrap(),
            Json(listing.body.clone()),
        )
    }

    async fn serve_fake(status: u16, body: serde_json::Value) -> (String, Arc<Listing>) {
        let listing = Arc::new(Listing {
            status,
            body,
            auth: Mutex::new(Vec::new()),
        });
        let app = Router::new()
            .route("/app/installations", get(installations))
            .with_state(listing.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (base, listing)
    }

    fn two_installations() -> serde_json::Value {
        serde_json::json!([
            {
                "id": 101,
                "account": {"login": "acme", "type": "Organization"},
                "repository_selection": "all",
                "suspended_at": null,
                "permissions": {
                    "contents": "write", "pull_requests": "write", "workflows": "write",
                    "checks": "read", "security_events": "read", "statuses": "read",
                    "issues": "read", "actions": "read", "metadata": "read"
                }
            },
            {
                "id": 202,
                "account": {"login": "rezmuh", "type": "User"},
                "repository_selection": "selected",
                "suspended_at": "2026-11-01T00:00:00Z",
                "permissions": {"contents": "write", "pull_requests": "write", "metadata": "read"}
            }
        ])
    }

    #[tokio::test]
    async fn the_installations_are_read_with_their_grants_and_repository_selection() {
        let (base, listing) = serve_fake(200, two_installations()).await;
        let found = installations_at(&reqwest::Client::new(), &base, "the-jwt")
            .await
            .unwrap();
        assert_eq!(found.len(), 2);

        let acme = found.iter().find(|i| i.account == "acme").unwrap();
        assert_eq!(acme.id, "101");
        assert_eq!(acme.account_type, "Organization");
        assert!(acme.all_repositories);
        assert!(!acme.suspended);
        assert_eq!(acme.permissions.len(), NEEDED.len());
        assert!(
            acme.permissions.iter().all(|p| p.ok),
            "{:?}",
            acme.permissions
        );

        let mine = found.iter().find(|i| i.account == "rezmuh").unwrap();
        assert_eq!(mine.id, "202");
        assert_eq!(mine.account_type, "User");
        assert!(!mine.all_repositories);
        assert!(mine.suspended);
        let workflows = mine
            .permissions
            .iter()
            .find(|p| p.key == "workflows")
            .unwrap();
        assert!(!workflows.ok);
        assert_eq!(workflows.granted, None);

        let auth = listing.auth.lock().unwrap();
        assert!(
            auth.iter().all(|a| a == "Bearer the-jwt"),
            "the listing was not signed with the app's JWT: {auth:?}"
        );
        assert!(!auth.is_empty());
    }

    #[test]
    fn a_needed_permission_is_granted_missing_or_too_weak() {
        let checked = check_permissions(&serde_json::json!({
            "contents": "write", "pull_requests": "read", "checks": "read"
        }));
        let keys: Vec<&str> = checked.iter().map(|p| p.key.as_str()).collect();
        let table: Vec<&str> = NEEDED.iter().map(|n| n.key).collect();
        assert_eq!(keys, table, "one entry per NEEDED row, in table order");

        let get = |key: &str| checked.iter().find(|p| p.key == key).unwrap();
        let contents = get("contents");
        assert!(contents.ok);
        assert_eq!(contents.granted.as_deref(), Some("write"));
        assert_eq!(contents.needed, "write");

        let pulls = get("pull_requests");
        assert!(!pulls.ok);
        assert_eq!(pulls.granted.as_deref(), Some("read"));
        assert_eq!(pulls.needed, "write");

        let workflows = get("workflows");
        assert!(!workflows.ok);
        assert_eq!(workflows.granted, None);
        assert_eq!(workflows.name, "Workflows");
        assert!(!workflows.serves.is_empty());

        let checks = get("checks");
        assert!(checks.ok);
        assert_eq!(checks.granted.as_deref(), Some("read"));

        let scanning = get("security_events");
        assert_eq!(scanning.name, "Code scanning alerts");
        assert!(!scanning.ok);
    }

    #[test]
    fn a_stronger_grant_than_needed_is_enough() {
        let checked = check_permissions(&serde_json::json!({
            "checks": "write", "actions": "admin"
        }));
        assert!(checked.iter().find(|p| p.key == "checks").unwrap().ok);
        assert!(checked.iter().find(|p| p.key == "actions").unwrap().ok);
    }

    #[tokio::test]
    async fn a_refused_listing_is_an_error_with_githubs_reason() {
        let (base, _listing) = serve_fake(
            401,
            serde_json::json!({"message": "A JSON web token could not be decoded"}),
        )
        .await;
        let error = installations_at(&reqwest::Client::new(), &base, "bad-jwt")
            .await
            .unwrap_err();
        let text = format!("{error:#}");
        assert!(
            text.contains("A JSON web token could not be decoded"),
            "{text}"
        );
    }

    #[test]
    fn every_permission_the_agent_token_asks_for_is_needed() {
        for name in AGENT_PERMISSIONS.iter().filter(|n| **n != "metadata") {
            assert!(
                NEEDED.iter().any(|n| n.key == *name),
                "the agent token asks for `{name}`, which NEEDED does not list"
            );
        }
        for key in [
            "contents",
            "pull_requests",
            "workflows",
            "checks",
            "security_events",
        ] {
            assert!(NEEDED.iter().any(|n| n.key == key), "`{key}` is not needed");
        }
        assert_eq!(
            NEEDED.iter().find(|n| n.key == "workflows").unwrap().level,
            "write"
        );
    }

    #[test]
    fn a_workflows_push_refusal_names_the_permission() {
        let error = "git could not push hulahoop/HUL-43: To github.com:rezmuh/hulahoop.git\n \
            ! [remote rejected] hulahoop/HUL-43 -> hulahoop/HUL-43 (refusing to allow a \
            GitHub App to create or update workflow `.github/workflows/ci.yml` without \
            `workflows` permission)\nerror: failed to push some refs";
        assert_eq!(missing_permission(error).map(|n| n.key), Some("workflows"));
    }

    #[test]
    fn a_refused_api_call_names_the_permission_its_call_needs() {
        let pull = "github refused the pull request (403 Forbidden): Resource not accessible by integration";
        assert_eq!(
            missing_permission(pull).map(|n| n.key),
            Some("pull_requests")
        );
        let review =
            "github refused the review (403 Forbidden): Resource not accessible by integration";
        assert_eq!(
            missing_permission(review).map(|n| n.key),
            Some("pull_requests")
        );
        let verdict = "github refused the verdict comment (403 Forbidden): Resource not accessible by integration";
        assert_eq!(
            missing_permission(verdict).map(|n| n.key),
            Some("pull_requests")
        );
        let checks =
            "github refused the check runs (403 Forbidden): Resource not accessible by integration";
        assert_eq!(missing_permission(checks).map(|n| n.key), Some("checks"));
        let push = "git could not push hulahoop/HUL-7: remote: Permission to rezmuh/hulahoop.git \
            denied to hulahoop[bot].\nfatal: unable to access 'https://github.com/rezmuh/hulahoop.git/': \
            The requested URL returned error: 403";
        assert_eq!(missing_permission(push).map(|n| n.key), Some("contents"));
    }

    #[test]
    fn an_ordinary_failure_names_no_permission() {
        assert!(missing_permission("main could not move forward").is_none());
        assert!(missing_permission("the checks did not finish within 60 minutes").is_none());
        assert!(missing_permission(
            "refusing to allow a GitHub App to do it without `made_up` permission"
        )
        .is_none());
        assert!(missing_permission("Resource not accessible by integration").is_none());
    }
}

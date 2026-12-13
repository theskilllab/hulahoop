//! Reading a pull request's reviews. A refused or unreadable answer is an
//! error, never an empty list: an empty list means nobody asks for changes.

use super::*;

/// The pull request's reviews, oldest first, as GitHub lists them.
pub(super) async fn read_reviews(
    http: &reqwest::Client,
    token: &str,
    owner: &str,
    repo: &str,
    number: i64,
) -> Result<Vec<Value>> {
    let response = http
        .get(format!(
            "{}/repos/{owner}/{repo}/pulls/{number}/reviews?per_page=100",
            github_api()
        ))
        .header("accept", "application/vnd.github+json")
        .header("user-agent", "hulahoop")
        .bearer_auth(token)
        .send()
        .await
        .context("reading the reviews")?;
    let status = response.status();
    let answer: Value = response.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        bail!(
            "github refused the reviews ({status}): {}",
            answer["message"].as_str().unwrap_or("no reason given")
        );
    }
    match answer {
        Value::Array(reviews) => Ok(reviews),
        _ => bail!("github's reviews answer was not a list"),
    }
}

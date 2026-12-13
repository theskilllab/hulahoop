use super::job_watch_checks;
use hulahoop_core::GITHUB_API_ENV;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// A GitHub that covers `o/r`, mints a token, reports one finished green check
/// on `abc`, and answers the reviews of pull request 7 with `reviews`.
async fn fake_github(reviews: (&'static str, &'static str)) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                let Some(head) = read_head(&mut socket).await else {
                    return;
                };
                let mut words = head.split_whitespace();
                let method = words.next().unwrap_or_default().to_string();
                let path = words.next().unwrap_or_default().to_string();
                let (status, body) = answer(&method, &path, reviews);
                let reply = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(reply.as_bytes()).await;
            });
        }
    });
    base
}

/// The request line and headers, after the body (if any) has arrived too.
async fn read_head(socket: &mut TcpStream) -> Option<String> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let size = socket.read(&mut chunk).await.unwrap_or(0);
        if size == 0 {
            return None;
        }
        buffer.extend_from_slice(&chunk[..size]);
        let text = String::from_utf8_lossy(&buffer).to_string();
        let Some(end) = text.find("\r\n\r\n") else {
            continue;
        };
        let length = text[..end]
            .lines()
            .find_map(|line| {
                line.to_ascii_lowercase()
                    .strip_prefix("content-length:")
                    .map(|value| value.trim().parse::<usize>().unwrap_or(0))
            })
            .unwrap_or(0);
        if buffer.len() >= end + 4 + length {
            return Some(text[..end].to_string());
        }
    }
}

fn answer(
    method: &str,
    path: &str,
    reviews: (&'static str, &'static str),
) -> (&'static str, &'static str) {
    match (method, path) {
        ("GET", "/repos/o/r/installation") => ("200 OK", r#"{"id":1}"#),
        ("POST", "/app/installations/1/access_tokens") => ("201 Created", r#"{"token":"t"}"#),
        ("GET", path) if path.starts_with("/repos/o/r/commits/abc/check-runs") => (
            "200 OK",
            r#"{"check_runs":[{"name":"ci","status":"completed","conclusion":"success"}]}"#,
        ),
        ("GET", path) if path.starts_with("/repos/o/r/pulls/7/reviews") => reviews,
        _ => ("404 Not Found", r#"{"message":"Not Found"}"#),
    }
}

/// Watch pull request 7 at `abc` on a fake GitHub whose reviews answer is `reviews`.
async fn watch(reviews: (&'static str, &'static str)) -> anyhow::Result<Value> {
    let mut test_env = super::TestEnv::new().await;
    test_env.set(GITHUB_API_ENV, fake_github(reviews).await);
    let spec = json!({
        "pull_request": {"number": 7, "sha": "abc", "app_token": "jwt"},
        "remote_url": "https://github.com/o/r.git",
    });
    job_watch_checks(&spec).await
}

/// A refused reviews request is not "nobody asks for changes": the watch fails
/// with GitHub's reason, so the server can name the missing permission.
#[tokio::test]
async fn a_refused_reviews_request_fails_the_check_watch() {
    let result = watch((
        "403 Forbidden",
        r#"{"message":"Resource not accessible by integration"}"#,
    ))
    .await;
    let error = result.expect_err("a refused reviews request must fail the watch");
    assert_eq!(
        error.to_string(),
        "github refused the reviews (403 Forbidden): Resource not accessible by integration"
    );
}

/// A successful answer that is not a list was not read, so it fails the watch.
#[tokio::test]
async fn reviews_that_are_not_a_list_fail_the_check_watch() {
    let result = watch(("200 OK", "{}")).await;
    let error = result.expect_err("an answer that is not a list must fail the watch");
    assert!(
        error.to_string().contains("was not a list"),
        "unexpected error: {error:#}"
    );
}

/// With no reviews, green checks succeed: the fake is wired, so the tests above
/// fail for the reason they name.
#[tokio::test]
async fn no_change_requests_let_green_checks_succeed() {
    let result = watch(("200 OK", "[]")).await.unwrap();
    assert_eq!(result["conclusion"], "success");
    assert_eq!(result["change_requests"], json!([]));
}

/// A standing change request turns green checks into "changes requested".
#[tokio::test]
async fn a_standing_change_request_is_reported() {
    let result = watch((
        "200 OK",
        r#"[{"user":{"login":"ana"},"state":"CHANGES_REQUESTED"}]"#,
    ))
    .await
    .unwrap();
    assert_eq!(result["conclusion"], "changes requested");
    assert_eq!(result["change_requests"], json!(["ana"]));
}

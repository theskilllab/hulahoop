use super::Executor;
use crate::client::{Client, Connection};
use serde_json::{json, Value};
use std::env;
use std::fs;
use std::fs::Permissions;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// A server that answers every POST with `{}` and keeps what it was sent.
async fn fake_server() -> (String, Arc<Mutex<Vec<(String, Value)>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let kept = seen.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let kept = kept.clone();
            tokio::spawn(async move {
                let mut buffer = Vec::new();
                let mut chunk = [0u8; 4096];
                let (head, body) = loop {
                    let size = socket.read(&mut chunk).await.unwrap_or(0);
                    if size == 0 {
                        return;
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
                        break (
                            text[..end].to_string(),
                            String::from_utf8_lossy(&buffer[end + 4..end + 4 + length]).to_string(),
                        );
                    }
                };
                let path = head
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or_default()
                    .to_string();
                kept.lock()
                    .unwrap()
                    .push((path, serde_json::from_str(&body).unwrap_or(Value::Null)));
                let _ = socket
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
                        .await;
            });
        }
    });
    (base, seen)
}

/// A Lumi answer whose harness refreshed its login hands the new entry
/// back before the login file goes — on success and on failure alike — and
/// its reply never carries the token it was given.
#[tokio::test]
async fn a_refreshed_lumi_login_is_handed_back_before_it_is_removed() {
    let mut test_env = super::TestEnv::new().await;
    let root = env::temp_dir().join(format!("hulahoop-handback-{}", uuid::Uuid::now_v7()));
    fs::create_dir_all(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let script = root.join("fake-harness.sh");
    fs::write(
            &script,
            r#"#!/bin/sh
given=$(cat "$HOME/.pi/agent/auth.json")
printf '%s' '{"openai-codex":{"type":"oauth","access":"fresh-access","refresh":"fresh-refresh","expires":2}}' > "$HOME/.pi/agent/auth.json"
echo "reply: $given"
[ "$2" = fail ] && exit 3
exit 0
"#,
        )
        .unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&script, Permissions::from_mode(0o755)).unwrap();
    }
    test_env.set("HULAHOOP_FAKE_SCRIPT", &script);
    let (base, seen) = fake_server().await;
    let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
    let executor = Executor::new(client, root.clone());

    let row = uuid::Uuid::now_v7();
    let given = json!({"openai-codex": {"type": "oauth", "access": "given-access-token-0123456789",
                                             "refresh": "given-refresh-token-0123456789", "expires": 1}});
    for model in ["ok", "fail"] {
        let job = uuid::Uuid::now_v7().to_string();
        let spec = json!({
            "artifact_dir": root.join(format!("work-{model}")),
            "payload": {"adapter": "fake", "model": model, "message": "hi", "system_prompt": ""},
            "credential": {
                "env": [],
                "files": [[".pi/agent/auth.json", given.to_string()]],
                "refresh": {"connector": "codex-sub", "row": row, "file": ".pi/agent/auth.json",
                            "key": "openai-codex", "format": "pi"},
            },
        });
        let result = executor.job_lumi(&root, &spec, &job).await;
        let home = root.join("home/lumi").join(&job);
        assert!(
            !home.join(".pi/agent/auth.json").exists(),
            "the login file is gone after the answer"
        );
        let posted = seen.lock().unwrap().clone();
        let (path, body) = posted.last().expect("a hand-back").clone();
        assert_eq!(path, format!("/internal/jobs/{job}/credential"));
        assert_eq!(body["connector"], "codex-sub");
        assert_eq!(body["row"], json!(row));
        assert_eq!(body["entry"]["access"], "fresh-access");
        match model {
            "ok" => {
                let reply = result.expect("an answer");
                let text = reply.to_string();
                assert!(!text.contains("given-access-token"), "{text}");
            }
            _ => assert!(result.is_err()),
        }
    }
    let _ = fs::remove_dir_all(root);
}

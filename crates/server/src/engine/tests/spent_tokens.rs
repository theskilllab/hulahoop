use super::*;
use std::path::PathBuf;
use std::{env, fs};

fn artifact_dir(tag: &str) -> PathBuf {
    let dir = env::temp_dir().join(format!("hulahoop-spent-tokens-{tag}-{}", Uuid::now_v7()));
    fs::create_dir_all(&dir).expect("create artifact dir");
    dir
}

#[tokio::test]
async fn a_finished_run_reports_the_usage_in_its_stream() {
    let dir = artifact_dir("usage");
    let stream = [
        r#"{"type":"message_update","usage":{"input":100,"output":10}}"#,
        r#"{"type":"message_update","usage":{"input":180,"output":30}}"#,
        r#"{"type":"message_end","message":{"usage":{"input":180,"output":30}}}"#,
    ]
    .join("\n");
    fs::write(dir.join("agent.jsonl"), stream).expect("write stream");
    assert_eq!(spent_tokens(&dir, None).await, (180, 30));
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_run_with_no_stream_spent_nothing_recorded() {
    let dir = artifact_dir("empty");
    assert_eq!(spent_tokens(&dir, None).await, (0, 0));
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_runner_that_could_only_send_the_tail_is_counted_from_it() {
    let dir = artifact_dir("tail");
    let tail = r#"{"type":"message_end","message":{"usage":{"input":42,"output":7}}}"#;
    assert_eq!(spent_tokens(&dir, Some(tail)).await, (42, 7));
    let _ = fs::remove_dir_all(&dir);
}

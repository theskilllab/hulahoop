//! Lumi's answer reads the same whichever harness carries it. Each recorded
//! envelope (Claude Code on opus, Pi on deepseek flash) is printed by a
//! stand-in harness with one answer text put in, and a whole Lumi job reads
//! it back. See `fixtures/lumi/README.md` for what was recorded and how.
use super::{Executor, TestEnv, Transcript};
use crate::client::{Client, Connection};
use serde_json::{json, Value};
use std::env;
use std::fs;
use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use uuid::Uuid;

const CLAUDE: &str = include_str!("fixtures/lumi/claude-opus.envelope.jsonl");
const PI: &str = include_str!("fixtures/lumi/pi-deepseek.envelope.jsonl");
const TOKEN: &str = "__LUMI_TEXT__";

/// The shapes that hold a complete answer object.
const OBJECT_SHAPES: [(&str, &str); 9] = [
    ("plain", include_str!("fixtures/lumi/shapes/plain.txt")),
    (
        "fenced-json",
        include_str!("fixtures/lumi/shapes/fenced-json.txt"),
    ),
    (
        "fenced-plain",
        include_str!("fixtures/lumi/shapes/fenced-plain.txt"),
    ),
    (
        "prose-around",
        include_str!("fixtures/lumi/shapes/prose-around.txt"),
    ),
    (
        "double-encoded",
        include_str!("fixtures/lumi/shapes/double-encoded.txt"),
    ),
    (
        "string-literal",
        include_str!("fixtures/lumi/shapes/string-literal.txt"),
    ),
    ("several", include_str!("fixtures/lumi/shapes/several.txt")),
    (
        "complete-then-truncated",
        include_str!("fixtures/lumi/shapes/complete-then-truncated.txt"),
    ),
    (
        "raw-newlines",
        include_str!("fixtures/lumi/shapes/raw-newlines.txt"),
    ),
];

/// The shapes with no answer object, which fall back to the text.
const FALLBACK_SHAPES: [(&str, &str); 2] = [
    (
        "truncated",
        include_str!("fixtures/lumi/shapes/truncated.txt"),
    ),
    (
        "no-object",
        include_str!("fixtures/lumi/shapes/no-object.txt"),
    ),
];

const EXAMPLE: &str = include_str!("fixtures/lumi/pi-deepseek-example.txt");

/// The envelope with `text` where the harness printed the answer.
fn envelope(recorded: &str, text: &str) -> String {
    let escaped = serde_json::to_string(text).unwrap();
    recorded.replace(TOKEN, &escaped[1..escaped.len() - 1])
}

/// A Lumi job whose stand-in harness prints one stream file, named by the
/// model, as the real harness would have printed it.
struct Lumi {
    root: PathBuf,
    executor: Executor,
    _env: TestEnv,
}

impl Lumi {
    async fn new() -> Lumi {
        let mut test_env = TestEnv::new().await;
        let root = env::temp_dir().join(format!("hulahoop-lumi-reply-{}", Uuid::now_v7()));
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let script = root.join("harness.sh");
        fs::write(&script, "#!/bin/sh\ncat \"$2\"\n").unwrap();
        fs::set_permissions(&script, Permissions::from_mode(0o755)).unwrap();
        test_env.set("HULAHOOP_FAKE_SCRIPT", &script);
        // No refreshed login, so the job posts nothing to the server.
        let client = Client::new(&Connection::remote(
            "http://127.0.0.1:9",
            "token",
            root.clone(),
        ))
        .unwrap();
        let executor = Executor::new(client, root.clone());
        Lumi {
            root,
            executor,
            _env: test_env,
        }
    }

    async fn answer(&self, stream: &str) -> Value {
        let job = Uuid::now_v7().to_string();
        let workdir = self.root.join("jobs").join(&job);
        fs::create_dir_all(&workdir).unwrap();
        let file = workdir.join("stream.jsonl");
        fs::write(&file, stream).unwrap();
        let spec = json!({
            "artifact_dir": workdir,
            "payload": {
                "adapter": "fake",
                "model": file,
                "message": "Which task should be planned next? [lumi-reply-fixture]",
                "system_prompt": "",
            },
        });
        self.executor
            .job_lumi(Path::new(&self.root), &spec, &job)
            .await
            .expect("an answer")
    }
}

impl Drop for Lumi {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn canonical() -> Value {
    serde_json::from_str(include_str!("fixtures/lumi/canonical.json")).unwrap()
}

#[tokio::test]
async fn every_shape_gives_the_same_answer_on_both_harnesses() {
    let lumi = Lumi::new().await;
    let canonical = canonical();
    for (name, text) in OBJECT_SHAPES {
        let claude = lumi.answer(&envelope(CLAUDE, text)).await;
        let pi = lumi.answer(&envelope(PI, text)).await;
        for (harness, result) in [("claude", &claude), ("pi", &pi)] {
            assert_eq!(result["format"], "object", "{name} on {harness}: {result}");
            assert_eq!(
                result["reply"], canonical["reply"],
                "{name} on {harness}: reply"
            );
            let mut keys: Vec<&String> = result.as_object().unwrap().keys().collect();
            keys.sort();
            assert_eq!(
                keys,
                ["chips", "format", "reply", "skipped"],
                "{name} on {harness}: a result carries no proposal"
            );
        }
        assert_eq!(claude, pi, "{name}: the harnesses agree");
    }
}

#[tokio::test]
async fn a_text_with_no_answer_falls_back_without_raw_json() {
    let lumi = Lumi::new().await;
    for (name, text) in FALLBACK_SHAPES {
        let claude = lumi.answer(&envelope(CLAUDE, text)).await;
        let pi = lumi.answer(&envelope(PI, text)).await;
        for (harness, result) in [("claude", &claude), ("pi", &pi)] {
            assert_eq!(result["format"], "text", "{name} on {harness}: {result}");
            assert!(
                result.get("proposal").is_none(),
                "{name} on {harness}: no proposal in {result}"
            );
            let reply = result["reply"].as_str().expect("a reply");
            assert!(
                !reply.trim_start().starts_with('{'),
                "{name} on {harness}: no raw JSON: {reply}"
            );
            assert!(
                !reply.contains("\"type\""),
                "{name} on {harness}: no transport: {reply}"
            );
        }
        assert_eq!(claude, pi, "{name}: the harnesses agree");
    }
}

/// An answer in the shape a Lumi on Pi + deepseek flash gives comes out as
/// its reply; the proposal it still writes is not passed on.
#[tokio::test]
async fn the_pi_deepseek_example_gives_a_readable_reply() {
    let lumi = Lumi::new().await;
    let pi = lumi.answer(&envelope(PI, EXAMPLE)).await;
    assert_eq!(pi["format"], "object", "{pi}");
    let reply = pi["reply"].as_str().expect("a reply");
    assert!(
        reply.starts_with("**Two tasks are waiting on a person"),
        "{reply}"
    );
    assert!(reply.contains('\n'), "the reply keeps its line breaks");
    assert!(!reply.contains("\"proposal\":"), "{reply}");
    assert!(pi.get("proposal").is_none(), "{pi}");
    let claude = lumi.answer(&envelope(CLAUDE, EXAMPLE)).await;
    assert_eq!(claude, pi, "the same text reads the same on Claude Code");
}

/// A Pi tool result is the content of what the tool read, not something the
/// agent said: a long file read after the last tool call never stands in for
/// the answer, for a Lumi job or a turn.
#[test]
fn a_pi_tool_result_is_never_the_final_text() {
    let answer = "Short answer.";
    let mut transcript = Transcript::default();
    for line in envelope(PI, answer).lines() {
        transcript.feed(line);
    }
    assert_eq!(transcript.final_text(), answer);
    let tool_result = json!({"type": "message_end", "message": {
        "role": "toolResult", "toolCallId": "call_2", "toolName": "read",
        "content": [{"type": "text", "text": "file content ".repeat(500)}],
    }});
    transcript.feed(&tool_result.to_string());
    assert_eq!(transcript.final_text(), answer);
}

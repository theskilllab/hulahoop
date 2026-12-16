use super::commands::Recorded;
use super::{checkout_lock, confinement, mirror_lock, run_command, Executor, LiveRun, TestEnv};
#[cfg(target_os = "linux")]
use crate::adapter;
#[cfg(target_os = "linux")]
use crate::adapter::Invocation;
use crate::client::{Client, Connection};
use crate::environment;
#[cfg(target_os = "linux")]
use crate::sandbox::{Confinement, Profile};
use crate::tools::UNREACHABLE;
use hulahoop_core::StopKind;
use serde_json::{json, Value};
use std::env;
use std::fs;
use std::fs::Permissions;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
#[cfg(target_os = "linux")]
use std::thread;
use std::time::Duration;
use std::time::Instant;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::time;

pub(super) type Seen = Arc<Mutex<Vec<(String, Value)>>>;

/// A server that answers each POST with what `answer` makes of it (no body
/// for `null`) and keeps what it was sent.
async fn fake_server(answer: impl Fn(&str) -> Value + Send + Sync + 'static) -> (String, Seen) {
    fake_server_with_status(move |path, _| (200, answer(path))).await
}

/// [`fake_server`] that also picks the status line, from the path and the
/// body it was sent.
pub(super) async fn fake_server_with_status(
    answer: impl Fn(&str, &Value) -> (u16, Value) + Send + Sync + 'static,
) -> (String, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen: Seen = Arc::default();
    let kept = seen.clone();
    let answer = Arc::new(answer);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let (kept, answer) = (kept.clone(), answer.clone());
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
                let parsed = serde_json::from_str(&body).unwrap_or(Value::Null);
                let (code, reply) = answer(&path, &parsed);
                kept.lock().unwrap().push((path, parsed));
                // Status 0: hang up without an answer, as a dead endpoint.
                if code == 0 {
                    return;
                }
                let text = if reply.is_null() {
                    String::new()
                } else {
                    reply.to_string()
                };
                let response = format!(
                        "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                        text.len()
                    );
                let _ = socket.write_all(response.as_bytes()).await;
            });
        }
    });
    (base, seen)
}

/// A repo-less run of the fake adapter, as a claim hands it out.
pub(super) fn envelope(root: &Path, run_id: &str) -> Value {
    json!({
        "run": { "id": run_id },
        "spec": {
            "checkout": "none",
            "adapter": "fake",
            "model": "fake",
            "prompt": "",
            "run_id": run_id,
            "timeout_minutes": 1,
            "artifact_dir": root.join("runs").join(run_id),
            "input_path": root.join("input.json"),
        },
        "need": { "memoryBytes": 1_000_000, "diskBytes": 1_000_000, "cpuCores": 0.5 },
    })
}

/// A fresh, canonical directory for one test.
pub(super) fn temp_root(tag: &str) -> PathBuf {
    let root = env::temp_dir().join(format!("hulahoop-{tag}-{}", uuid::Uuid::now_v7()));
    fs::create_dir_all(&root).unwrap();
    root.canonicalize().unwrap()
}

pub(super) fn executable(path: &Path, text: &str) {
    use std::os::unix::fs::PermissionsExt;
    fs::write(path, text).unwrap();
    fs::set_permissions(path, Permissions::from_mode(0o755)).unwrap();
}

/// Hands out `envelopes` to claims, one each, then nothing; `heartbeat`
/// is the answer to every heartbeat.
async fn serve(envelopes: Vec<Value>, heartbeat: Value) -> (String, Seen) {
    let queue = Arc::new(Mutex::new(envelopes.into_iter()));
    fake_server(move |path| match path {
        "/internal/runs/claim" => queue.lock().unwrap().next().unwrap_or(Value::Null),
        "/internal/jobs/claim" => Value::Null,
        path if path.ends_with("/heartbeat") => heartbeat.clone(),
        _ => json!({}),
    })
    .await
}

pub(super) async fn until_finished(live: &[LiveRun], seconds: u64) {
    for _ in 0..seconds * 10 {
        if live.iter().all(LiveRun::is_finished) {
            return;
        }
        time::sleep(Duration::from_millis(100)).await;
    }
}

pub(super) fn posted_to(seen: &Seen, path: &str) -> Vec<Value> {
    seen.lock()
        .unwrap()
        .iter()
        .filter(|(to, _)| to == path)
        .map(|(_, body)| body.clone())
        .collect()
}

/// What the fake server's `/mcp` answers to `tools/list`: the tools a run
/// token is offered.
fn mcp_tools(names: &[&str]) -> (u16, Value) {
    let tools: Vec<Value> = names.iter().map(|name| json!({ "name": name })).collect();
    (
        200,
        json!({ "jsonrpc": "2.0", "id": 1, "result": { "tools": tools } }),
    )
}

/// [`serve`] whose `/mcp` answers `mcp`.
async fn serve_with_mcp(envelopes: Vec<Value>, mcp: (u16, Value)) -> (String, Seen) {
    let queue = Arc::new(Mutex::new(envelopes.into_iter()));
    fake_server_with_status(move |path, _| match path {
        "/internal/runs/claim" => (200, queue.lock().unwrap().next().unwrap_or(Value::Null)),
        "/internal/jobs/claim" => (200, Value::Null),
        "/mcp" => mcp.clone(),
        _ => (200, json!({})),
    })
    .await
}

pub(super) const TOOLS_SKILL: &str =
    "---\nname: hulahoop\ndescription: test copy\n---\n\nEnd with `record_verdict`.\n";
pub(super) const RUN_TOKEN: &str = "hrt_0123456789abcdef_run_token";

/// The agent finds the MCP endpoint at the runner's own server address,
/// its run token beside it, and in its home the settings that name the
/// endpoint and the skill the server sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_is_handed_the_mcp_endpoint_of_its_server() {
    let mut test_env = TestEnv::new().await;
    let root = temp_root("mcp-env");
    let run = uuid::Uuid::now_v7().to_string();
    // The run's artifact directory is writable inside the sandbox, so the
    // agent leaves what it found there.
    let seen_dir = root.join("runs").join(&run);
    let script = root.join("fake-agent.sh");
    executable(
        &script,
        &format!(
            "#!/bin/sh\nseen='{}'\n{}",
            seen_dir.display(),
            r#"tools="$HOME/.hulahoop-tools"
cp "$tools/mcp.json" "$seen/mcp.json"
cp "$tools/skills/hulahoop/SKILL.md" "$seen/SKILL.md"
cp "$tools/.claude-plugin/plugin.json" "$seen/plugin.json"
[ -e "$tools/.mcp.json" ] && touch "$seen/plugin-mcp"
printf '{"type":"message_end","message":{"role":"assistant","content":[{"type":"text","text":"url=%s token=%s"}]}}\n' "$HULAHOOP_MCP_URL" "${HULAHOOP_MCP_TOKEN:+set}"
"#
        ),
    );
    test_env.set("HULAHOOP_FAKE_SCRIPT", &script);
    let mut handed = envelope(&root, &run);
    handed["spec"]["mcp_token"] = json!(RUN_TOKEN);
    handed["spec"]["tools_skill"] = json!(TOOLS_SKILL);
    let (base, seen) =
        serve_with_mcp(vec![handed], mcp_tools(&["read_task", "record_verdict"])).await;
    let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
    let executor = Executor::new(client, root.clone());
    let mut live: Vec<LiveRun> = Vec::new();
    assert!(executor.tick("runner", &mut live, 4).await.unwrap());
    until_finished(&live, 30).await;

    let posts = posted_to(&seen, &format!("/internal/runs/{run}/complete"));
    let body = posts.first().expect("the run completed");
    assert_eq!(body["status"], "succeeded", "{}", body["error"]);
    let text = body["body"].as_str().unwrap_or_default();
    assert!(text.contains(&format!("url={base}/mcp ")), "{text}");
    assert!(text.contains("token=set"), "{text}");

    // The runner asked the endpoint for its tools before the agent ran.
    let asked = posted_to(&seen, "/mcp");
    assert!(
        asked.iter().any(|body| body["method"] == "tools/list"),
        "{asked:?}"
    );
    // The settings: the address as written, the token only as a variable.
    let settings = fs::read_to_string(seen_dir.join("mcp.json"))
        .expect("the settings were in the run home while the agent ran");
    assert!(!settings.contains(RUN_TOKEN), "{settings}");
    let settings: Value = serde_json::from_str(&settings).unwrap();
    let entry = &settings["mcpServers"]["hulahoop"];
    assert_eq!(entry["url"], format!("{base}/mcp"));
    assert_eq!(
        entry["headers"]["Authorization"],
        "Bearer ${HULAHOOP_MCP_TOKEN}"
    );
    assert_eq!(
        fs::read_to_string(seen_dir.join("SKILL.md")).unwrap(),
        TOOLS_SKILL
    );
    let plugin: Value =
        serde_json::from_str(&fs::read_to_string(seen_dir.join("plugin.json")).unwrap()).unwrap();
    assert_eq!(plugin["name"], "hulahoop");
    assert!(!seen_dir.join("plugin-mcp").exists());
    drop(test_env);
    let _ = fs::remove_dir_all(root);
}

/// What one repo-less run with Hulahoop's tools left behind.
pub(super) struct ToolTurn {
    pub(super) completion: Value,
    /// `HULAHOOP_TURN_PASS` of each time the agent was started, in order.
    pub(super) passes: Vec<String>,
    pub(super) prompts: Vec<Value>,
    /// Every line the agent printed to stdout.
    lines: Vec<String>,
    run: String,
}

/// Runs one repo-less fake turn handed Hulahoop's tools. The agent prints
/// `pass=<HULAHOOP_TURN_PASS or first>` and then runs `script` (shell);
/// `/mcp` answers its `n`th request with `mcp(n)`, the turn-result lookup
/// its `n`th with `turn_result(n)`.
pub(super) async fn tool_turn(
    tag: &str,
    script: &str,
    mcp: Answer,
    turn_result: Answer,
) -> ToolTurn {
    harness_turn(tag, "fake", script, mcp, turn_result).await
}

/// [`tool_turn`] for `adapter`: for `pi` or `claude_code` the script is
/// a stand-in for the harness's program, found first on PATH.
async fn harness_turn(
    tag: &str,
    adapter: &str,
    script: &str,
    mcp: Answer,
    turn_result: Answer,
) -> ToolTurn {
    harness_turn_with(tag, adapter, script, mcp, turn_result, |_, _, _| {}).await
}

/// [`harness_turn`], with `prepare` given the test's root, the envelope
/// about to be handed out and the environment, before the run is claimed.
pub(super) async fn harness_turn_with(
    tag: &str,
    adapter: &str,
    script: &str,
    mcp: Answer,
    turn_result: Answer,
    prepare: impl FnOnce(&Path, &mut Value, &mut TestEnv),
) -> ToolTurn {
    let mut test_env = TestEnv::new().await;
    let root = temp_root(tag);
    let text = format!("#!/bin/sh\necho \"pass=${{HULAHOOP_TURN_PASS:-first}}\"\n{script}\n");
    let run = uuid::Uuid::now_v7().to_string();
    let mut handed = envelope(&root, &run);
    if adapter == "fake" {
        let path = root.join("fake-agent.sh");
        executable(&path, &text);
        test_env.set("HULAHOOP_FAKE_SCRIPT", &path);
    } else {
        let bin = root.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let program = if adapter == "pi" { "pi" } else { "claude" };
        executable(&bin.join(program), &text);
        executable(
            &bin.join("direnv"),
            "#!/bin/sh\ncase \"$1\" in\n  exec) shift 2; exec \"$@\" ;;\n  *) exit 0 ;;\nesac\n",
        );
        let path = env::var("PATH").unwrap_or_default();
        test_env.set("PATH", format!("{}:{path}", bin.display()));
        handed["spec"]["adapter"] = json!(adapter);
        handed["spec"]["model"] = json!("");
    }
    handed["spec"]["sandbox"] = json!("off");
    handed["spec"]["mcp_token"] = json!(RUN_TOKEN);
    handed["spec"]["tools_skill"] = json!(TOOLS_SKILL);
    prepare(&root, &mut handed, &mut test_env);
    let queue = Arc::new(Mutex::new(vec![handed].into_iter()));
    let (lookups, calls) = (Arc::new(Mutex::new(0usize)), Arc::new(Mutex::new(0usize)));
    let (base, seen) = fake_server_with_status(move |path, _| match path {
        "/internal/runs/claim" => (200, queue.lock().unwrap().next().unwrap_or(Value::Null)),
        "/internal/jobs/claim" => (200, Value::Null),
        "/mcp" => mcp(next(&calls)),
        path if path.ends_with("/turn-result") => turn_result(next(&lookups)),
        _ => (200, json!({})),
    })
    .await;
    let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
    let executor = Executor::new(client, root.clone());
    let mut live: Vec<LiveRun> = Vec::new();
    assert!(executor.tick("runner", &mut live, 4).await.unwrap());
    until_finished(&live, 60).await;
    let completion = posted_to(&seen, &format!("/internal/runs/{run}/complete"))
        .first()
        .expect("the run completed")
        .clone();
    let events = posted_to(&seen, &format!("/internal/runs/{run}/events"));
    let prompts = events
        .iter()
        .filter(|event| event["kind"] == "prompt")
        .cloned()
        .collect();
    drop(test_env);
    let _ = fs::remove_dir_all(root);
    let lines = events
        .iter()
        .filter(|event| event["kind"] == "stdout")
        .filter_map(|event| event["payload"]["line"].as_str())
        .map(|line| line.trim().to_string())
        .collect();
    ToolTurn {
        completion,
        passes: passes_of(&events),
        prompts,
        lines,
        run,
    }
}

/// A closing message as the fake adapter's JSON line.
pub(super) fn closing(text: &str) -> String {
    let message = json!({"type": "message_end", "message": {"role": "assistant",
            "content": [{"type": "text", "text": text}]}});
    format!("cat <<'EOF'\n{message}\nEOF")
}

pub(super) fn tools_up() -> Answer {
    Arc::new(|_| mcp_tools(&["read_task", "record_verdict", "ask_question"]))
}

pub(super) fn nothing_recorded() -> Answer {
    Arc::new(|_| {
        (
            200,
            json!({"verdict": null, "question": null, "commit_title": null}),
        )
    })
}

pub(super) fn verdict_recorded() -> Answer {
    Arc::new(|_| {
        (
            200,
            json!({"verdict": "done", "question": null, "commit_title": null}),
        )
    })
}

/// A turn that exits cleanly without recording a verdict or a question is
/// asked once more, in the same session, with a message that names the
/// tools and no marker. Its closing message stays the first pass's; the
/// completion says it was reminded and carries no verdict of its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_that_owes_its_result_is_reminded_once() {
    let handover = "The handover: what I did, and the checks I ran. ".repeat(4);
    let script = format!(
        "if [ \"$HULAHOOP_TURN_PASS\" = reminder ]; then\n{}\nelse\n{}\nfi",
        closing("Still nothing."),
        closing(&handover)
    );
    let turn = tool_turn("owes-result", &script, tools_up(), nothing_recorded()).await;
    let body = &turn.completion;
    assert_eq!(turn.passes, ["first", "reminder"], "{body}");
    assert_eq!(body["status"], "succeeded", "{}", body["error"]);
    assert_eq!(body["exit_code"], 0);
    assert_eq!(body["reminded"], true);
    assert!(
        body["verdict"].is_null() && body["question"].is_null(),
        "{body}"
    );
    assert_eq!(
        body["body"].as_str().unwrap_or_default().trim(),
        handover.trim()
    );

    assert_eq!(turn.prompts.len(), 2, "one prompt event per pass");
    let reminder = turn.prompts[1]["payload"]["text"]
        .as_str()
        .unwrap_or_default();
    assert!(reminder.contains("record_verdict"), "{reminder}");
    assert!(reminder.contains("ask_question"), "{reminder}");
    for word in [
        "marker",
        "HULAHOOP_VERDICT",
        "HULAHOOP_QUESTION",
        "HULAHOOP_COMMIT",
        "HULAHOOP_MEMORY",
    ] {
        assert!(
            !reminder.contains(word),
            "the reminder names {word}: {reminder}"
        );
    }
}

/// A turn that recorded its verdict owes nothing: it is started once,
/// and a closing message that names a verdict in the old form is only
/// text, never a verdict on the completion.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_that_recorded_its_result_is_not_reminded() {
    let script = closing("Done.\n\nHULAHOOP_VERDICT: approved");
    let turn = tool_turn("recorded", &script, tools_up(), verdict_recorded()).await;
    let body = &turn.completion;
    assert_eq!(turn.passes, ["first"], "{body}");
    assert_eq!(body["status"], "succeeded", "{}", body["error"]);
    assert_eq!(body["reminded"], false);
    assert!(
        body["verdict"].is_null(),
        "nothing is read from prose: {body}"
    );
    assert!(body["question"].is_null(), "{body}");
}

/// Tools that answered when the run started but not when the turn owes
/// its call fail the run as a failure of the host, with the unreachable
/// reason, and the agent is not started again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tools_that_vanish_before_the_reminder_fail_the_run_as_unreachable() {
    let turn = tool_turn(
        "tools-vanish",
        &closing("The handover."),
        Arc::new(|call| {
            if call == 0 {
                mcp_tools(&["record_verdict"])
            } else {
                (503, json!({"error": "gone"}))
            }
        }),
        nothing_recorded(),
    )
    .await;
    let body = &turn.completion;
    assert_eq!(turn.passes, ["first"], "{body}");
    assert_eq!(body["status"], "failed", "{body}");
    let error = body["error"].as_str().unwrap_or_default();
    assert!(error.contains(UNREACHABLE), "{error}");
    assert!(error.contains("503"), "{error}");
    assert_eq!(body["stop_kind"], "tools_unreachable", "{body}");
}

/// A reminder pass that itself fails does not fail the run: the first
/// pass's clean exit stands, and the server decides what the missing
/// result means.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reminder_that_fails_does_not_fail_the_run() {
    let script = format!(
            "if [ \"$HULAHOOP_TURN_PASS\" = reminder ]; then\necho 'broke on the reminder' >&2\nexit 4\nfi\n{}",
            closing("The handover.")
        );
    let turn = tool_turn("reminder-fails", &script, tools_up(), nothing_recorded()).await;
    let body = &turn.completion;
    assert_eq!(turn.passes, ["first", "reminder"], "{body}");
    assert_eq!(body["status"], "succeeded", "{body}");
    assert_eq!(body["exit_code"], 0);
    assert!(body["error"].is_null(), "{body}");
    assert_eq!(body["reminded"], true);
    assert_eq!(
        body["body"].as_str().unwrap_or_default().trim(),
        "The handover."
    );
}

/// The arguments of each pass, from the `argv=` lines a stand-in printed.
fn argvs(turn: &ToolTurn) -> Vec<Vec<String>> {
    turn.lines
        .iter()
        .filter_map(|line| line.strip_prefix("argv="))
        .map(|args| args.split_whitespace().map(str::to_string).collect())
        .collect()
}

/// The value after `flag` in `args`, if the flag is there.
fn flag_value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    let at = args.iter().position(|arg| arg == flag)?;
    args.get(at + 1).map(String::as_str)
}

/// The reminder goes to the same Claude Code session: the first pass pins
/// the session to the run's id, the reminder resumes it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_claude_code_turn_is_reminded_in_its_own_session() {
    let turn = harness_turn(
        "claude-session",
        "claude_code",
        "echo \"argv=$*\"",
        tools_up(),
        nothing_recorded(),
    )
    .await;
    assert_eq!(turn.passes, ["first", "reminder"], "{}", turn.completion);
    let argvs = argvs(&turn);
    assert_eq!(argvs.len(), 2, "{:?}", turn.lines);
    let session = flag_value(&argvs[0], "--session-id")
        .expect("the first pass pins its session")
        .to_string();
    assert_eq!(session, turn.run, "the run's id is the session's");
    assert_eq!(flag_value(&argvs[0], "--resume"), None);
    assert_eq!(flag_value(&argvs[1], "--resume"), Some(session.as_str()));
    assert_eq!(flag_value(&argvs[1], "--session-id"), None);
    assert_eq!(turn.completion["reminded"], true);
}

/// Pi keeps a session for a turn with tools: both passes name the same
/// session id and directory, and neither runs without a session.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pi_turn_is_reminded_in_its_own_session() {
    let turn = harness_turn(
        "pi-session",
        "pi",
        "echo \"argv=$*\"",
        tools_up(),
        nothing_recorded(),
    )
    .await;
    assert_eq!(turn.passes, ["first", "reminder"], "{}", turn.completion);
    let argvs = argvs(&turn);
    assert_eq!(argvs.len(), 2, "{:?}", turn.lines);
    for args in &argvs {
        assert!(!args.iter().any(|arg| arg == "--no-session"), "{args:?}");
    }
    let session = flag_value(&argvs[0], "--session-id").expect("a pinned session");
    assert_eq!(flag_value(&argvs[1], "--session-id"), Some(session));
    let dir = flag_value(&argvs[0], "--session-dir").expect("a session directory");
    assert!(dir.ends_with(".pi/agent/sessions"), "{dir}");
    assert_eq!(flag_value(&argvs[1], "--session-dir"), Some(dir));
}

/// A stand-in `pi` that reports which providers the login file in its home
/// holds and whether `PI_API_KEY` is set, never the keys themselves: the
/// redactor strips secrets from posted output.
const REPORTS_ITS_LOGIN: &str = r#"for provider in opencode-go host-provider; do
  grep -q "\"$provider\"" "$HOME/.pi/agent/auth.json" 2>/dev/null && echo "login=$provider"
done
echo "pi_api_key=${PI_API_KEY:-unset}""#;

/// Runs a Pi turn on a host whose own `~/.pi/agent/auth.json` and
/// `PI_API_KEY` hold another provider's login, handed `credential`; returns
/// the `login=` and `pi_api_key=` lines the stand-in printed.
async fn pi_turn_on_a_signed_in_host(tag: &str, credential: Value) -> (Vec<String>, Value) {
    let turn = harness_turn_with(
        tag,
        "pi",
        REPORTS_ITS_LOGIN,
        tools_up(),
        verdict_recorded(),
        |root, handed, test_env| {
            let host = root.join("host");
            fs::create_dir_all(host.join(".pi/agent")).unwrap();
            fs::write(
                host.join(".pi/agent/auth.json"),
                r#"{"host-provider":{"type":"api_key","key":"host-key"}}"#,
            )
            .unwrap();
            test_env.set("HOME", &host);
            test_env.set("PI_API_KEY", "host-pi-key");
            handed["spec"]["model"] = json!("opencode-go/glm-5");
            handed["spec"]["credential"] = credential;
        },
    )
    .await;
    let reported = turn
        .lines
        .iter()
        .filter(|line| line.starts_with("login=") || line.starts_with("pi_api_key="))
        .cloned()
        .collect();
    (reported, turn.completion)
}

/// A Pi turn signs in with the `auth.json` the server generated from the
/// OpenCode Go key, never with the host's own Pi login or `PI_API_KEY`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pi_turn_signs_in_with_the_generated_auth_file_only() {
    let (reported, completion) = pi_turn_on_a_signed_in_host(
        "pi-generated-login",
        json!({
            "env": [],
            "files": [[".pi/agent/auth.json",
                       r#"{"opencode-go":{"type":"api_key","key":"ocg-key"}}"#]],
        }),
    )
    .await;
    assert_eq!(completion["status"], "succeeded", "{completion}");
    assert_eq!(reported, ["login=opencode-go", "pi_api_key=unset"]);
}

/// Pi has no host login: a Pi turn handed no credential gets neither the
/// host's `auth.json` nor its `PI_API_KEY`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pi_turn_without_a_credential_gets_nothing_from_the_host() {
    let (reported, completion) =
        pi_turn_on_a_signed_in_host("pi-no-host-login", json!({ "env": [], "files": [] })).await;
    assert_eq!(completion["status"], "succeeded", "{completion}");
    assert_eq!(reported, ["pi_api_key=unset"]);
}

/// Asserts a run stopped before its agent: `sentinel` was never written,
/// one completion says why, no prompt event was posted, the reason is on
/// the run's events, and the run's home is gone.
fn assert_stopped_before_the_agent(
    seen: &Seen,
    run: &str,
    sentinel: &Path,
    data_dir: &Path,
    reason: &str,
) {
    assert!(!sentinel.exists(), "the agent was started");
    let completed = posted_to(seen, &format!("/internal/runs/{run}/complete"));
    assert_eq!(completed.len(), 1, "exactly one completion: {completed:?}");
    let body = &completed[0];
    assert_eq!(body["status"], "failed", "{body}");
    assert_eq!(body["stop_kind"], "tools_unreachable", "{body}");
    let error = body["error"].as_str().unwrap_or_default();
    assert!(
        error.starts_with("the run could not reach Hulahoop's tools: "),
        "{error}"
    );
    assert!(
        error.contains(reason),
        "the reason {reason:?} is missing: {error}"
    );
    assert!(error.contains("hulahoop doctor"), "{error}");
    assert!(!body.to_string().contains(RUN_TOKEN), "{body}");
    let events = posted_to(seen, &format!("/internal/runs/{run}/events"));
    assert!(
        !events.iter().any(|event| event["kind"] == "prompt"),
        "no prompt was sent: {events:?}"
    );
    assert!(
        events.iter().any(|event| event["kind"] == "stderr"
            && event
                .to_string()
                .contains("could not reach Hulahoop's tools")),
        "the run's events say why: {events:?}"
    );
    assert!(
        !data_dir.join("home/runs").join(run).exists(),
        "the run home was removed"
    );
}

/// A run on a task with no repository whose tools cannot be reached is
/// stopped before the agent starts, whichever way the endpoint fails.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_whose_tools_cannot_be_reached_never_starts_its_agent() {
    for (tag, mcp, reason) in [
        ("hung-up", (0, Value::Null), ""),
        ("unauthorized", (401, json!({ "error": "no" })), "401"),
        ("no-verdict", mcp_tools(&["read_task"]), "record_verdict"),
    ] {
        let mut test_env = TestEnv::new().await;
        let root = temp_root(&format!("mcp-{tag}"));
        let sentinel = root.join("agent-ran");
        let script = root.join("fake-agent.sh");
        executable(
            &script,
            &format!("#!/bin/sh\ntouch '{}'\necho 'Done.'\n", sentinel.display()),
        );
        test_env.set("HULAHOOP_FAKE_SCRIPT", &script);
        let run = uuid::Uuid::now_v7().to_string();
        let mut handed = envelope(&root, &run);
        handed["spec"]["sandbox"] = json!("off");
        handed["spec"]["mcp_token"] = json!(RUN_TOKEN);
        handed["spec"]["tools_skill"] = json!(TOOLS_SKILL);
        let (base, seen) = serve_with_mcp(vec![handed], mcp).await;
        let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
        let executor = Executor::new(client, root.clone());
        let mut live: Vec<LiveRun> = Vec::new();
        assert!(executor.tick("runner", &mut live, 4).await.unwrap());
        until_finished(&live, 30).await;
        assert_stopped_before_the_agent(&seen, &run, &sentinel, &root, reason);
        drop(test_env);
        let _ = fs::remove_dir_all(root);
    }
}

/// A Pi run the server handed no token cannot reach the tools either: it
/// stops before `pi` is started. (The fake adapter without a token runs
/// as before; every other fake run in this module is that case.)
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pi_run_without_a_token_never_starts_pi() {
    let mut test_env = TestEnv::new().await;
    let root = temp_root("mcp-no-token");
    let sentinel = root.join("agent-ran");
    let bin = root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    executable(
        &bin.join("pi"),
        &format!("#!/bin/sh\ntouch '{}'\n", sentinel.display()),
    );
    // The dev shell's PATH is this one, so `pi` is the stand-in above.
    executable(
        &bin.join("direnv"),
        "#!/bin/sh\ncase \"$1\" in\n  exec) shift 2; exec \"$@\" ;;\n  *) exit 0 ;;\nesac\n",
    );
    let path = env::var("PATH").unwrap_or_default();
    test_env.set("PATH", format!("{}:{path}", bin.display()));
    let run = uuid::Uuid::now_v7().to_string();
    let mut handed = envelope(&root, &run);
    handed["spec"]["sandbox"] = json!("off");
    handed["spec"]["adapter"] = json!("pi");
    handed["spec"]["model"] = json!("anthropic/x");
    handed["spec"]["tools_skill"] = json!(TOOLS_SKILL);
    let (base, seen) =
        serve_with_mcp(vec![handed], mcp_tools(&["read_task", "record_verdict"])).await;
    let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
    let executor = Executor::new(client, root.clone());
    let mut live: Vec<LiveRun> = Vec::new();
    assert!(executor.tick("runner", &mut live, 4).await.unwrap());
    until_finished(&live, 30).await;
    assert_stopped_before_the_agent(&seen, &run, &sentinel, &root, "no address or token");
    drop(test_env);
    let _ = fs::remove_dir_all(root);
}

/// The run with a repository goes through the same check: with the
/// endpoint refusing the token, its agent never starts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_in_a_checkout_whose_tools_cannot_be_reached_never_starts_its_agent() {
    let mut test_env = TestEnv::new().await;
    let root = temp_root("mcp-checkout");
    let bin = root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    executable(
        &bin.join("direnv"),
        "#!/bin/sh\ncase \"$1\" in\n  exec) shift 2; exec \"$@\" ;;\n  *) exit 0 ;;\nesac\n",
    );
    executable(&bin.join("just"), "#!/bin/sh\nexit 0\n");
    let path = env::var("PATH").unwrap_or_default();
    test_env.set("PATH", format!("{}:{path}", bin.display()));
    let sentinel = root.join("agent-ran");
    let script = root.join("fake-agent.sh");
    executable(
        &script,
        &format!("#!/bin/sh\ntouch '{}'\necho 'Done.'\n", sentinel.display()),
    );
    test_env.set("HULAHOOP_FAKE_SCRIPT", &script);

    let origin = root.join("origin");
    fs::create_dir_all(&origin).unwrap();
    sh(&origin, "git", &["init", "-q", "-b", "main"]);
    fs::write(origin.join("a.txt"), "one\n").unwrap();
    fs::write(origin.join(".envrc"), "use flake\n").unwrap();
    fs::write(origin.join(".gitignore"), ".hulahoop/\n").unwrap();
    sh(&origin, "git", &["add", "-A"]);
    sh(
        &origin,
        "git",
        &[
            "-c",
            "user.email=t@example.test",
            "-c",
            "user.name=t",
            "commit",
            "-qm",
            "one",
        ],
    );

    let data = root.join("data");
    let mirror = data.join("mirrors").join(uuid::Uuid::now_v7().to_string());
    let run = uuid::Uuid::now_v7().to_string();
    let envelope = json!({
        "run": { "id": run },
        "spec": {
            "adapter": "fake",
            "model": "fake",
            "prompt": "",
            "run_id": run,
            "agent_name": "Developer",
            "timeout_minutes": 1,
            "sandbox": "off",
            "artifact_dir": data.join("runs").join(&run),
            "input_path": data.join("input.json"),
            "repo_path": mirror,
            "clone_url": origin,
            "checkout_project_id": uuid::Uuid::now_v7(),
            "issue_id": uuid::Uuid::now_v7(),
            "base_bookmark": "main",
            "attempt": 1,
            "issue": { "title": "Tidy" },
            "mcp_token": RUN_TOKEN,
            "tools_skill": TOOLS_SKILL,
        },
        "need": { "memoryBytes": 1_000_000, "diskBytes": 1_000_000, "cpuCores": 0.5 },
    });
    fs::create_dir_all(&data).unwrap();
    let (base, seen) = serve_with_mcp(vec![envelope], (401, json!({ "error": "no" }))).await;
    let client = Client::new(&Connection::remote(&base, "token", data.clone())).unwrap();
    let executor = Executor::new(client, data.clone());
    let mut live: Vec<LiveRun> = Vec::new();
    assert!(executor.tick("runner", &mut live, 4).await.unwrap());
    until_finished(&live, 60).await;
    assert_stopped_before_the_agent(&seen, &run, &sentinel, &data, "401");
    drop(test_env);
    let _ = fs::remove_dir_all(root);
}

/// The runner trims a closing message before posting it: a multi-megabyte
/// one goes out under the server's body limit, marked as trimmed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_multi_megabyte_closing_message_is_trimmed_before_it_is_posted() {
    let mut test_env = TestEnv::new().await;
    let root = temp_root("huge-closing");
    let script = root.join("fake-agent.sh");
    executable(
            &script,
            concat!(
                "#!/bin/sh\n",
                "printf '%s' '{\"type\":\"message_end\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"'\n",
                "head -c 5000000 /dev/zero | tr '\\0' 'x'\n",
                "printf '%s\\n' '\\n\\nThe end of the handover.\"}]}}'\n",
            ),
        );
    test_env.set("HULAHOOP_FAKE_SCRIPT", &script);
    let run = uuid::Uuid::now_v7().to_string();
    let (base, seen) = serve(vec![envelope(&root, &run)], json!({})).await;
    let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
    let executor = Executor::new(client, root.clone());
    let mut live: Vec<LiveRun> = Vec::new();
    assert!(executor.tick("runner", &mut live, 4).await.unwrap());
    until_finished(&live, 30).await;

    let posts = posted_to(&seen, &format!("/internal/runs/{run}/complete"));
    let body = posts.first().expect("the run completed");
    assert_eq!(body["status"], "succeeded", "{}", body["error"]);
    let text = body["body"].as_str().unwrap();
    assert!(
        text.len() <= hulahoop_core::COMPLETION_TEXT_LIMIT + 1024,
        "the closing message was trimmed to {} bytes",
        text.len()
    );
    assert!(text.contains("dropped"), "the trim says so");
    assert!(
        body["verdict"].is_null() && body["question"].is_null(),
        "a completion carries no verdict or question read from prose: {}",
        body
    );
    assert!(
        !text.contains("The end of the handover."),
        "the end of the text was cut"
    );
    assert!(body.to_string().len() < hulahoop_core::COMPLETION_BODY_LIMIT);
    drop(test_env);
    let _ = fs::remove_dir_all(root);
}

/// A completion the server still refuses as too large is posted again in
/// minimal form, which keeps whether the turn was reminded and says the
/// rest was dropped. It carries no verdict: none is read from prose.
#[tokio::test]
async fn a_refused_completion_is_retried_minimal_with_its_reminder() {
    let (base, seen) = fake_server_with_status(|path, body| {
        if path.ends_with("/complete") && body["plan"].is_string() {
            (413, json!({}))
        } else {
            (200, json!({}))
        }
    })
    .await;
    let root = temp_root("refused");
    let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
    let executor = Executor::new(client, root.clone());
    let full = json!({
        "status": "succeeded",
        "exit_code": 0,
        "error": Value::Null,
        "diff": "diff --git a/x b/x\n+x\n",
        "changed_paths": ["x"],
        "commit": "abc123",
        "reminded": true,
        "body": "The review.",
        "plan": "a plan",
        "artifact_limit_hit": false,
        "transcript": "lines",
    });
    executor.post_completion("run-1", full).await.unwrap();

    let posts = posted_to(&seen, "/internal/runs/run-1/complete");
    assert_eq!(posts.len(), 2, "refused once, then posted again");
    let minimal = &posts[1];
    assert_eq!(minimal["status"], "succeeded");
    assert_eq!(minimal["reminded"], true);
    assert!(minimal["verdict"].is_null(), "{minimal}");
    assert!(minimal["question"].is_null(), "{minimal}");
    assert_eq!(minimal["commit"], "abc123");
    assert_eq!(minimal["diff"], "");
    assert!(minimal["plan"].is_null());
    assert!(minimal["body"]
        .as_str()
        .unwrap()
        .starts_with("[the rest of this completion was dropped"));
    drop(root);
}

/// The runner's counts survive both the trim and the minimal completion:
/// they were counted from the uncut diff, which neither of them keeps.
#[tokio::test]
async fn the_diff_counts_survive_a_trimmed_and_a_minimal_completion() {
    let (base, seen) = fake_server_with_status(|path, body| {
        if path.ends_with("/complete") && body["plan"].is_string() {
            (413, json!({}))
        } else {
            (200, json!({}))
        }
    })
    .await;
    let root = temp_root("refused-counts");
    let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
    let executor = Executor::new(client, root.clone());
    let full = json!({
        "status": "succeeded",
        "diff": "diff --git a/x b/x\n+x\n",
        "changed_paths": ["x"],
        "commit": "abc123",
        "body": "Done.",
        "plan": "a plan",
        "additions": 43,
        "deletions": 1,
    });
    executor.post_completion("run-1", full).await.unwrap();

    let posts = posted_to(&seen, "/internal/runs/run-1/complete");
    assert_eq!(posts.len(), 2, "refused once, then posted again");
    for post in &posts {
        assert_eq!(post["additions"], 43, "{post}");
        assert_eq!(post["deletions"], 1, "{post}");
    }
    assert_eq!(posts[1]["diff"], "", "the minimal one has no diff to count");
    drop(root);
}

/// A minimal completion that is refused too is an error, not a success.
#[tokio::test]
async fn a_refused_minimal_completion_is_an_error() {
    let (base, seen) = fake_server_with_status(|_, _| (413, json!({}))).await;
    let root = temp_root("refused-twice");
    let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
    let executor = Executor::new(client, root.clone());
    let result = executor
        .post_completion("run-3", json!({"status": "succeeded", "body": "x"}))
        .await;
    assert!(result.is_err());
    assert_eq!(posted_to(&seen, "/internal/runs/run-3/complete").len(), 2);
}

/// The retry is for a refusal only, and only once: any other failure is
/// returned after a single post.
#[tokio::test]
async fn only_a_413_is_retried() {
    let (base, seen) = fake_server_with_status(|_, _| (500, json!({}))).await;
    let root = temp_root("not-413");
    let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
    let executor = Executor::new(client, root.clone());
    let result = executor
        .post_completion("run-2", json!({"status": "succeeded", "body": "x"}))
        .await;
    assert!(result.is_err());
    assert_eq!(posted_to(&seen, "/internal/runs/run-2/complete").len(), 1);
}

/// Two runs claimed one after the other execute at the same time: each
/// one's agent waits until the other's has started, and both finish and
/// report what they used. Each has a home of its own while it runs, so
/// one run's connector login never reaches the other, and the homes go
/// with the runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_runs_execute_side_by_side() {
    let mut test_env = TestEnv::new().await;
    let root = temp_root("side-by-side");
    let marks = root.join("started");
    let homes = root.join("homes");
    fs::create_dir_all(&marks).unwrap();
    fs::create_dir_all(&homes).unwrap();
    let script = root.join("fake-agent.sh");
    executable(
            &script,
            &format!(
                "#!/bin/sh\ntouch '{marks}'/\"$HULAHOOP_RUN_ID\"\necho \"$HOME\" > '{homes}'/\"$HULAHOOP_RUN_ID\"\nif grep -q connector-A \"$HOME/.pi/agent/auth.json\" 2>/dev/null; then echo yes; else echo no; fi > '{homes}'/\"$HULAHOOP_RUN_ID\".login\ni=0\nwhile [ \"$(ls '{marks}' | wc -l)\" -lt 2 ]; do\n  i=$((i+1)); [ $i -gt 200 ] && exit 7\n  sleep 0.1\ndone\necho 'both runs are going'\n",
                marks = marks.display(),
                homes = homes.display(),
            ),
        );
    test_env.set("HULAHOOP_FAKE_SCRIPT", &script);

    let runs = [
        uuid::Uuid::now_v7().to_string(),
        uuid::Uuid::now_v7().to_string(),
    ];
    let mut first = envelope(&root, &runs[0]);
    // The two runs meet in a directory neither of them owns, which a sandbox
    // rightly does not allow; `a_sandboxed_turn_...` covers the sandbox.
    first["spec"]["sandbox"] = json!("off");
    let mut second = envelope(&root, &runs[1]);
    second["spec"]["sandbox"] = json!("off");
    first["spec"]["credential"] = json!({
        "env": [],
        "files": [[".pi/agent/auth.json", "{\"connector-A\":{\"type\":\"api_key\",\"key\":\"k\"}}"]],
    });
    let (base, seen) = serve(vec![first, second], json!({})).await;
    let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
    let executor = Executor::new(client, root.clone());

    let mut live: Vec<LiveRun> = Vec::new();
    assert!(executor.tick("runner", &mut live, 4).await.unwrap());
    assert!(executor.tick("runner", &mut live, 4).await.unwrap());
    assert_eq!(live.len(), 2, "the loop went on while the first run ran");
    until_finished(&live, 30).await;
    assert!(live.iter().all(LiveRun::is_finished));

    let claims = posted_to(&seen, "/internal/runs/claim");
    assert!(claims[0]["capacity"].is_object(), "{}", claims[0]);
    assert_eq!(claims[0]["capacity"]["running"], 0);
    assert_eq!(claims[1]["capacity"]["running"], 1);
    assert_eq!(claims[1]["capacity"]["maxRuns"], 4);
    assert!(claims[1]["capacity"]["pressure"].is_boolean());
    for run in &runs {
        let body = posted_to(&seen, &format!("/internal/runs/{run}/complete"));
        let body = body.first().expect("the run completed");
        assert_eq!(body["status"], "succeeded", "{body}");
        assert!(body["peakMemoryBytes"].is_u64(), "{body}");
        assert!(body["diskGrowthBytes"].is_u64(), "{body}");
    }

    let home = |run: &str| PathBuf::from(fs::read_to_string(homes.join(run)).unwrap().trim());
    let login = |run: &str| {
        fs::read_to_string(homes.join(format!("{run}.login")))
            .unwrap()
            .trim()
            .to_string()
    };
    assert_ne!(home(&runs[0]), home(&runs[1]), "each run has its own home");
    for run in &runs {
        assert_eq!(home(run), root.join("home/runs").join(run));
        assert!(!home(run).exists(), "a run's home goes with the run");
    }
    assert_eq!(login(&runs[0]), "yes", "the connector run has its login");
    assert_eq!(login(&runs[1]), "no", "the other run never sees it");
    let cached = fs::read_to_string(root.join("home/fake/.pi/agent/auth.json")).unwrap_or_default();
    assert!(
        !cached.contains("connector-A"),
        "a connector login is never cached"
    );
    drop(test_env);
    let _ = fs::remove_dir_all(root);
}

/// The runner records the task message it sends as a `prompt` run event,
/// once, before anything the agent prints: the transcript shows it from
/// there, whichever harness ran.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_task_message_is_posted_as_a_prompt_event_before_any_output() {
    let mut test_env = TestEnv::new().await;
    let root = temp_root("prompt-event");
    let script = root.join("fake-agent.sh");
    executable(&script, "#!/bin/sh\necho 'one line of output'\n");
    test_env.set("HULAHOOP_FAKE_SCRIPT", &script);
    let run = uuid::Uuid::now_v7().to_string();
    let mut spec = envelope(&root, &run);
    spec["spec"]["sandbox"] = json!("off");
    let (base, seen) = serve(vec![spec], json!({})).await;
    let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
    let executor = Executor::new(client, root.clone());
    let mut live: Vec<LiveRun> = Vec::new();
    assert!(executor.tick("runner", &mut live, 4).await.unwrap());
    until_finished(&live, 30).await;

    let completed = posted_to(&seen, &format!("/internal/runs/{run}/complete"));
    let body = completed.first().expect("the run completed");
    assert_eq!(body["status"], "succeeded", "{}", body["error"]);

    let events = posted_to(&seen, &format!("/internal/runs/{run}/events"));
    let prompts: Vec<&Value> = events
        .iter()
        .filter(|event| event["kind"] == "prompt")
        .collect();
    assert_eq!(
        prompts.len(),
        1,
        "exactly one prompt event per run: {events:?}"
    );
    let text = prompts[0]["payload"]["text"]
        .as_str()
        .expect("the prompt event carries the message as text");
    assert!(text.starts_with("You are "), "{text}");
    let input = root.join("input.json");
    assert!(
        text.contains(&input.display().to_string()),
        "the message names the input file: {text}"
    );
    // The run's own `checkout` and `prepared` events and its `Prepared in`
    // line may come first; the prompt precedes everything the agent printed.
    let prompt_at = events.iter().position(|event| event["kind"] == "prompt");
    let output_at = events
        .iter()
        .position(|event| {
            let runner_line = event["payload"]["line"]
                .as_str()
                .is_some_and(|line| line.starts_with("Prepared in "));
            (event["kind"] == "stdout" || event["kind"] == "stderr") && !runner_line
        })
        .expect("the agent's line was forwarded");
    assert!(prompt_at < Some(output_at), "{events:?}");
    drop(test_env);
    let _ = fs::remove_dir_all(root);
}

/// With every slot taken the runner still claims, with its room: the
/// server hands no run to a full runner, but may grant a live one build
/// room. The claim carries the host's room, so there is no separate report.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_full_runner_still_claims_with_its_room_and_starts_nothing() {
    let mut test_env = TestEnv::new().await;
    let root = temp_root("full");
    let release = root.join("release");
    let script = root.join("fake-agent.sh");
    executable(
            &script,
            &format!(
                "#!/bin/sh\ni=0\nwhile [ ! -e '{release}' ]; do\n  i=$((i+1)); [ $i -gt 300 ] && exit 7\n  sleep 0.1\ndone\n",
                release = release.display()
            ),
        );
    test_env.set("HULAHOOP_FAKE_SCRIPT", &script);
    let run = uuid::Uuid::now_v7().to_string();
    let (base, seen) = serve(vec![envelope(&root, &run)], json!({})).await;
    let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
    let executor = Executor::new(client, root.clone());

    let mut live: Vec<LiveRun> = Vec::new();
    assert!(executor.tick("runner", &mut live, 1).await.unwrap());
    assert!(!executor.tick("runner", &mut live, 1).await.unwrap());
    assert_eq!(live.len(), 1);
    let claims = posted_to(&seen, "/internal/runs/claim");
    assert_eq!(claims.len(), 2, "the full runner claimed once more");
    assert_eq!(claims[1]["rooms"], true, "{}", claims[1]);
    assert_eq!(claims[1]["capacity"]["running"], 1, "{}", claims[1]);
    assert_eq!(claims[1]["capacity"]["maxRuns"], 1, "{}", claims[1]);
    assert!(
        posted_to(&seen, "/internal/runner/capacity").is_empty(),
        "the claim carries the room"
    );

    fs::write(&release, "").unwrap();
    until_finished(&live, 30).await;
    assert!(live.iter().all(LiveRun::is_finished));
    drop(test_env);
    let _ = fs::remove_dir_all(root);
}

/// A run the disk guard picked is killed and, unlike one the server
/// stopped, reports itself: failed, with the reason a person can act on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_stopped_for_disk_reports_why() {
    let mut test_env = TestEnv::new().await;
    let root = temp_root("disk-full");
    let script = root.join("fake-agent.sh");
    executable(&script, "#!/bin/sh\nsleep 60\necho 'never stopped'\n");
    test_env.set("HULAHOOP_FAKE_SCRIPT", &script);
    let run = uuid::Uuid::now_v7().to_string();
    let (base, seen) = serve(vec![envelope(&root, &run)], json!({})).await;
    let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
    let executor = Executor::new(client, root.clone());

    let started = Instant::now();
    let mut live: Vec<LiveRun> = Vec::new();
    assert!(executor.tick("runner", &mut live, 4).await.unwrap());
    live[0].watch.stop_for_disk();
    until_finished(&live, 30).await;
    assert!(live.iter().all(LiveRun::is_finished));
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "the agent was stopped, not waited for"
    );
    let completions = posted_to(&seen, &format!("/internal/runs/{run}/complete"));
    assert_eq!(completions.len(), 1, "the run reports how it ended");
    assert_eq!(completions[0]["status"], "failed", "{}", completions[0]);
    let error = completions[0]["error"].as_str().unwrap_or_default();
    assert!(error.starts_with("the disk is nearly full"), "got {error}");
    assert_eq!(completions[0]["stop_kind"], "disk", "{}", completions[0]);
    drop(test_env);
    let _ = fs::remove_dir_all(root);
}

/// A run the memory guard stopped is killed and reports the kind it was
/// stopped with, which the server decides from: queued again beside other
/// runs, or the only run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_stopped_for_memory_reports_its_kind() {
    for (tag, kind) in [
        ("memory-queued", StopKind::MemoryQueued),
        ("memory-lone", StopKind::MemoryLone),
    ] {
        let mut test_env = TestEnv::new().await;
        let root = temp_root(tag);
        let script = root.join("fake-agent.sh");
        executable(&script, "#!/bin/sh\nsleep 60\necho 'never stopped'\n");
        test_env.set("HULAHOOP_FAKE_SCRIPT", &script);
        let run = uuid::Uuid::now_v7().to_string();
        let (base, seen) = serve(vec![envelope(&root, &run)], json!({})).await;
        let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
        let executor = Executor::new(client, root.clone());

        let mut live: Vec<LiveRun> = Vec::new();
        assert!(executor.tick("runner", &mut live, 4).await.unwrap());
        live[0]
            .watch
            .stop_for_memory(kind, "Reworded: stopped for memory.".to_string());
        until_finished(&live, 30).await;
        let completions = posted_to(&seen, &format!("/internal/runs/{run}/complete"));
        assert_eq!(completions.len(), 1, "the run reports how it ended");
        let body = &completions[0];
        assert_eq!(body["status"], "failed", "{body}");
        assert_eq!(body["stop_kind"], kind.as_str(), "{body}");
        assert!(
            body["error"]
                .as_str()
                .is_some_and(|error| error.starts_with("Reworded: stopped for memory.")),
            "{body}"
        );
        drop(test_env);
        let _ = fs::remove_dir_all(root);
    }
}

/// A run the server has cancelled (or declared dead) stops on the runner
/// too: the heartbeat's reply says so, the agent's group is killed, and
/// the run is not reported again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_the_server_stopped_stops_here_too() {
    let mut test_env = TestEnv::new().await;
    let root = temp_root("stopped");
    let script = root.join("fake-agent.sh");
    executable(&script, "#!/bin/sh\nsleep 60\necho 'never stopped'\n");
    test_env.set("HULAHOOP_FAKE_SCRIPT", &script);
    let run = uuid::Uuid::now_v7().to_string();
    let (base, seen) = serve(
        vec![envelope(&root, &run)],
        json!({ "ok": true, "status": "cancelled" }),
    )
    .await;
    let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
    let executor = Executor::new(client, root.clone());

    let started = Instant::now();
    let mut live: Vec<LiveRun> = Vec::new();
    assert!(executor.tick("runner", &mut live, 4).await.unwrap());
    until_finished(&live, 30).await;
    assert!(live.iter().all(LiveRun::is_finished));
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "the agent was stopped, not waited for"
    );
    assert!(
        posted_to(&seen, &format!("/internal/runs/{run}/complete")).is_empty(),
        "the server already ended the run"
    );
    assert!(!root.join("home/runs").join(&run).exists());
    drop(test_env);
    let _ = fs::remove_dir_all(root);
}

/// A cleanup waits for a run still in the task's checkout, and deletes it
/// once that run is done.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cleanup_waits_for_the_run_in_its_checkout() {
    let root = temp_root("cleanup-waits");
    let (project, issue) = (uuid::Uuid::now_v7(), uuid::Uuid::now_v7());
    let checkout = root
        .join("checkouts")
        .join(project.to_string())
        .join(issue.to_string());
    fs::create_dir_all(&checkout).unwrap();
    let (base, seen) = serve(Vec::new(), json!({})).await;
    let client = Client::new(&Connection::remote(&base, "token", root.clone())).unwrap();
    let executor = Executor::new(client, root.clone());
    let job = uuid::Uuid::now_v7();
    let cleanup = json!({
        "job": { "id": job },
        "spec": {
            "kind": "cleanup",
            "repo_path": root.join("mirrors/none"),
            "payload": { "project_id": project, "issue_id": issue },
        },
    });

    let in_use = checkout_lock(&checkout);
    let run = in_use.lock().await;
    let waiting = tokio::spawn(async move { executor.run_job_apart(cleanup).await });
    time::sleep(Duration::from_millis(300)).await;
    assert!(!waiting.is_finished(), "the cleanup waits for the run");
    assert!(checkout.exists());
    drop(run);
    time::timeout(Duration::from_secs(10), waiting)
        .await
        .expect("the cleanup goes once the run is done")
        .unwrap()
        .unwrap();
    assert!(!checkout.exists());
    assert_eq!(
        posted_to(&seen, &format!("/internal/jobs/{job}/complete")).len(),
        1
    );
    let _ = fs::remove_dir_all(root);
}

pub(super) fn sh(cwd: &Path, program: &str, args: &[&str]) -> String {
    let output = Command::new(program)
        .args(args)
        .current_dir(cwd)
        .env("JJ_USER", "t")
        .env("JJ_EMAIL", "t@example.test")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{program} {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// Runs one turn in a real checkout whose agent changes a file and closes
/// with `closing`; the server answers the run's turn-result lookup with
/// `turn_result`. Returns the description of the commit the turn reported.
async fn described_commit(tag: &str, closing: &str, turn_result: (u16, Value)) -> String {
    checkout_turn(tag, closing, Arc::new(move |_| turn_result.clone()), None)
        .await
        .description
}

/// The answer a fake endpoint gives to its `n`th request (from 0).
pub(super) type Answer = Arc<dyn Fn(usize) -> (u16, Value) + Send + Sync>;

/// What one checkout turn left behind.
struct CheckoutTurn {
    description: String,
    completion: Value,
    /// `HULAHOOP_TURN_PASS` of each time the agent was started, in order
    /// (`first` when it was unset).
    passes: Vec<String>,
    /// The `prompt` events the runner posted, one per pass.
    prompts: Vec<Value>,
}

/// The agent's passes, from the `pass=` lines it printed to stdout.
pub(super) fn passes_of(events: &[Value]) -> Vec<String> {
    events
        .iter()
        .filter(|event| event["kind"] == "stdout")
        .filter_map(|event| event["payload"]["line"].as_str())
        .filter_map(|line| line.trim().strip_prefix("pass="))
        .map(str::to_string)
        .collect()
}

/// [`described_commit`] with the turn-result answer picked per lookup,
/// and, with `mcp`, Hulahoop's tools handed to the run: `/mcp` answers
/// its `n`th request with `mcp(n)`.
#[expect(
    clippy::too_many_lines,
    reason = "longer than the limit when it was set; split it"
)]
async fn checkout_turn(
    tag: &str,
    closing: &str,
    turn_result: Answer,
    mcp: Option<Answer>,
) -> CheckoutTurn {
    let mut test_env = TestEnv::new().await;
    let root = temp_root(tag);
    let bin = root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    executable(
        &bin.join("direnv"),
        "#!/bin/sh\ncase \"$1\" in\n  exec) shift 2; exec \"$@\" ;;\n  *) exit 0 ;;\nesac\n",
    );
    executable(&bin.join("just"), "#!/bin/sh\nexit 0\n");
    let path = env::var("PATH").unwrap_or_default();
    test_env.set("PATH", format!("{}:{path}", bin.display()));
    let script = root.join("fake-agent.sh");
    let message = json!({"type": "message_end", "message": {"role": "assistant",
            "content": [{"type": "text", "text": closing}]}});
    executable(
            &script,
            &format!(
                "#!/bin/sh\necho \"pass=${{HULAHOOP_TURN_PASS:-first}}\"\necho two > a.txt\ncat <<'EOF'\n{message}\nEOF\n"
            ),
        );
    test_env.set("HULAHOOP_FAKE_SCRIPT", &script);

    let origin = root.join("origin");
    fs::create_dir_all(&origin).unwrap();
    sh(&origin, "git", &["init", "-q", "-b", "main"]);
    fs::write(origin.join("a.txt"), "one\n").unwrap();
    fs::write(origin.join(".envrc"), "use flake\n").unwrap();
    fs::write(origin.join(".gitignore"), ".hulahoop/\n").unwrap();
    sh(&origin, "git", &["add", "-A"]);
    sh(
        &origin,
        "git",
        &[
            "-c",
            "user.email=t@example.test",
            "-c",
            "user.name=t",
            "commit",
            "-qm",
            "one",
        ],
    );

    let data = root.join("data");
    let mirror = data.join("mirrors").join(uuid::Uuid::now_v7().to_string());
    let run = uuid::Uuid::now_v7().to_string();
    let envelope = json!({
        "run": { "id": run },
        "spec": {
            "adapter": "fake",
            "model": "fake",
            "prompt": "",
            "run_id": run,
            "agent_name": "Developer",
            "timeout_minutes": 1,
            "artifact_dir": data.join("runs").join(&run),
            "input_path": data.join("input.json"),
            "repo_path": mirror,
            "clone_url": origin,
            "checkout_project_id": uuid::Uuid::now_v7(),
            "issue_id": uuid::Uuid::now_v7(),
            "base_bookmark": "main",
            "attempt": 1,
            "issue": { "title": "Tidy" },
        },
        "need": { "memoryBytes": 1_000_000, "diskBytes": 1_000_000, "cpuCores": 0.5 },
    });
    let mut envelope = envelope;
    if mcp.is_some() {
        envelope["spec"]["mcp_token"] = json!(RUN_TOKEN);
        envelope["spec"]["tools_skill"] = json!(TOOLS_SKILL);
    }
    let queue = Arc::new(Mutex::new(vec![envelope].into_iter()));
    let (lookups, calls) = (Arc::new(Mutex::new(0usize)), Arc::new(Mutex::new(0usize)));
    let (base, seen) = fake_server_with_status(move |path, _| match path {
        "/internal/runs/claim" => (200, queue.lock().unwrap().next().unwrap_or(Value::Null)),
        "/internal/jobs/claim" => (200, Value::Null),
        "/mcp" => match &mcp {
            Some(mcp) => mcp(next(&calls)),
            None => (404, json!({})),
        },
        path if path.ends_with("/turn-result") => turn_result(next(&lookups)),
        _ => (200, json!({})),
    })
    .await;
    fs::create_dir_all(&data).unwrap();
    let client = Client::new(&Connection::remote(&base, "token", data.clone())).unwrap();
    let executor = Executor::new(client, data.clone());
    let mut live: Vec<LiveRun> = Vec::new();
    assert!(executor.tick("runner", &mut live, 4).await.unwrap());
    until_finished(&live, 60).await;
    let body = posted_to(&seen, &format!("/internal/runs/{run}/complete"));
    let body = body.first().expect("the run completed").clone();
    assert_eq!(body["status"], "succeeded", "{body}");
    let commit = body["commit"]
        .as_str()
        .expect("the turn committed")
        .to_string();
    let description = sh(
        &mirror,
        "jj",
        &[
            "--ignore-working-copy",
            "log",
            "--no-graph",
            "-r",
            &commit,
            "-T",
            "description",
        ],
    );
    let events = posted_to(&seen, &format!("/internal/runs/{run}/events"));
    let prompts = events
        .iter()
        .filter(|event| event["kind"] == "prompt")
        .cloned()
        .collect();
    drop(test_env);
    let _ = fs::remove_dir_all(root);
    CheckoutTurn {
        description,
        completion: body,
        passes: passes_of(&events),
        prompts,
    }
}

/// The current count, then one more.
fn next(counter: &Mutex<usize>) -> usize {
    let mut count = counter.lock().unwrap();
    *count += 1;
    *count - 1
}

/// A commit title the agent named through MCP describes the turn's commit;
/// a line in its closing message that looks like one is only text.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_commit_title_named_by_tool_describes_the_commit() {
    let described = described_commit(
        "commit-tool",
        "Changed it.\n\nHULAHOOP_COMMIT: Marker subject\nHULAHOOP_VERDICT: done",
        (
            200,
            json!({"verdict": null, "question": null, "commit_title": "Tool subject"}),
        ),
    )
    .await;
    assert_eq!(described, "Tool subject");
}

/// A failed lookup, or a run that named nothing, falls back to the task's
/// title. Nothing is read out of the closing message, not even a line
/// shaped like the old commit marker.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_named_title_the_task_title_describes_the_commit() {
    let failed = described_commit(
        "commit-fallback",
        "Changed it.\n\nHULAHOOP_COMMIT: Marker subject\nHULAHOOP_VERDICT: done",
        (500, json!({"error": "boom"})),
    )
    .await;
    assert_eq!(failed, "Tidy", "the closing message named no commit");
    let title = described_commit(
        "commit-title",
        "Changed it.\n\nHULAHOOP_COMMIT: Marker subject",
        (
            200,
            json!({"verdict": null, "question": null, "commit_title": null}),
        ),
    )
    .await;
    assert_eq!(title, "Tidy");
}

/// The completion of a turn that changed a file carries the lines the
/// change adds and removes, counted by the runner: the fake agent turns
/// `one` into `two` in `a.txt`. The `.hulahoop/` files the runner writes do
/// not count.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_completion_carries_the_counts_of_its_diff() {
    let turn = checkout_turn(
        "diff-size",
        "Changed it.",
        Arc::new(|_| {
            (
                200,
                json!({"verdict": "done", "question": null, "commit_title": "Change a"}),
            )
        }),
        None,
    )
    .await;
    let completion = &turn.completion;
    assert!(completion["commit"].is_string(), "{completion}");
    assert_eq!(completion["additions"], 1, "{completion}");
    assert_eq!(completion["deletions"], 1, "{completion}");
}

/// A checkout turn that changed files, recorded its verdict and named no
/// commit owes the title: it is asked once more, in the same session. A
/// title named then describes the commit; without one the task's title
/// does, and the turn is not asked a third time.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_that_changed_files_and_named_no_commit_is_reminded() {
    let tools: Answer = Arc::new(|_| mcp_tools(&["record_verdict", "name_commit"]));
    let named = checkout_turn(
        "commit-reminded",
        "Changed it.",
        Arc::new(|lookup| {
            let title = if lookup == 0 {
                Value::Null
            } else {
                json!("Named when asked")
            };
            (
                200,
                json!({"verdict": "done", "question": null, "commit_title": title}),
            )
        }),
        Some(tools.clone()),
    )
    .await;
    assert_eq!(named.passes, ["first", "reminder"], "{}", named.completion);
    assert_eq!(named.prompts.len(), 2, "one prompt event per pass");
    let reminder = named.prompts[1]["payload"]["text"]
        .as_str()
        .unwrap_or_default();
    assert!(reminder.contains("name_commit"), "{reminder}");
    assert!(
        !reminder.contains("record_verdict"),
        "the verdict was recorded: {reminder}"
    );
    assert_eq!(named.completion["status"], "succeeded");
    assert_eq!(named.completion["reminded"], true);
    assert_eq!(named.description, "Named when asked");

    let unnamed = checkout_turn(
        "commit-still-unnamed",
        "Changed it.",
        Arc::new(|_| {
            (
                200,
                json!({"verdict": "done", "question": null, "commit_title": null}),
            )
        }),
        Some(tools),
    )
    .await;
    assert_eq!(
        unnamed.passes,
        ["first", "reminder"],
        "asked once, not twice"
    );
    assert_eq!(unnamed.completion["reminded"], true);
    assert_eq!(unnamed.description, "Tidy");
}

/// A checkout turn that recorded its verdict and named its commit owes
/// nothing and is started once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_checkout_turn_that_owes_nothing_is_not_reminded() {
    let turn = checkout_turn(
        "commit-owes-nothing",
        "Changed it.",
        Arc::new(|_| {
            (
                200,
                json!({"verdict": "done", "question": null, "commit_title": "Tidy up"}),
            )
        }),
        Some(Arc::new(|_| mcp_tools(&["record_verdict", "name_commit"]))),
    )
    .await;
    assert_eq!(turn.passes, ["first"]);
    assert_eq!(turn.prompts.len(), 1);
    assert_eq!(turn.completion["reminded"], false);
    assert_eq!(turn.description, "Tidy up");
}

/// A turn tidies the mirror before it reports: the server starts the
/// task's next turn the moment it hears, and that turn must not race the
/// abandon of this one's empty commit. `direnv` and `just` are stand-ins
/// here, so the turn needs no dev shell.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[expect(
    clippy::too_many_lines,
    reason = "longer than the limit when it was set; split it"
)]
async fn a_turn_tidies_the_mirror_before_it_reports() {
    let mut test_env = TestEnv::new().await;
    let root = temp_root("tidy");
    let bin = root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    executable(
        &bin.join("direnv"),
        "#!/bin/sh\ncase \"$1\" in\n  exec) shift 2; exec \"$@\" ;;\n  *) exit 0 ;;\nesac\n",
    );
    executable(&bin.join("just"), "#!/bin/sh\nexit 0\n");
    let path = env::var("PATH").unwrap_or_default();
    test_env.set("PATH", format!("{}:{path}", bin.display()));
    let script = root.join("fake-agent.sh");
    executable(&script, "#!/bin/sh\necho 'read it, changed nothing'\n");
    test_env.set("HULAHOOP_FAKE_SCRIPT", &script);

    let origin = root.join("origin");
    fs::create_dir_all(&origin).unwrap();
    sh(&origin, "git", &["init", "-q", "-b", "main"]);
    fs::write(origin.join("a.txt"), "one\n").unwrap();
    fs::write(origin.join(".envrc"), "use flake\n").unwrap();
    fs::write(origin.join(".gitignore"), ".hulahoop/\n").unwrap();
    sh(&origin, "git", &["add", "-A"]);
    sh(
        &origin,
        "git",
        &[
            "-c",
            "user.email=t@example.test",
            "-c",
            "user.name=t",
            "commit",
            "-qm",
            "one",
        ],
    );

    let data = root.join("data");
    let mirror = data.join("mirrors").join(uuid::Uuid::now_v7().to_string());
    let run = uuid::Uuid::now_v7().to_string();
    let envelope = json!({
        "run": { "id": run },
        "spec": {
            "adapter": "fake",
            "model": "fake",
            "prompt": "",
            "run_id": run,
            "agent_name": "Developer",
            "timeout_minutes": 1,
            "artifact_dir": data.join("runs").join(&run),
            "input_path": data.join("input.json"),
            "repo_path": mirror,
            "clone_url": origin,
            "checkout_project_id": uuid::Uuid::now_v7(),
            "issue_id": uuid::Uuid::now_v7(),
            "base_bookmark": "main",
            "attempt": 1,
            "issue": { "title": "Tidy" },
        },
        "need": { "memoryBytes": 1_000_000, "diskBytes": 1_000_000, "cpuCores": 0.5 },
    });
    // What the mirror's last operation was when the run reported.
    let at_report: Arc<Mutex<Option<String>>> = Arc::default();
    let (kept, watched, queue) = (
        at_report.clone(),
        mirror.clone(),
        Arc::new(Mutex::new(vec![envelope].into_iter())),
    );
    let (base, seen) = fake_server(move |path| match path {
        "/internal/runs/claim" => queue.lock().unwrap().next().unwrap_or(Value::Null),
        "/internal/jobs/claim" => Value::Null,
        path if path.ends_with("/complete") => {
            let output = Command::new("jj")
                .args([
                    "--ignore-working-copy",
                    "op",
                    "log",
                    "--no-graph",
                    "-n",
                    "1",
                    "-T",
                    "description",
                ])
                .current_dir(&watched)
                .output()
                .unwrap();
            *kept.lock().unwrap() = Some(String::from_utf8_lossy(&output.stdout).to_string());
            json!({})
        }
        _ => json!({}),
    })
    .await;
    fs::create_dir_all(&data).unwrap();
    let client = Client::new(&Connection::remote(&base, "token", data.clone())).unwrap();
    let executor = Executor::new(client, data.clone());

    let mut live: Vec<LiveRun> = Vec::new();
    assert!(executor.tick("runner", &mut live, 4).await.unwrap());
    until_finished(&live, 60).await;
    assert!(live.iter().all(LiveRun::is_finished));
    let body = posted_to(&seen, &format!("/internal/runs/{run}/complete"));
    let body = body.first().expect("the run completed");
    assert_eq!(body["status"], "succeeded", "{body}");
    assert!(
        body["commit"].is_null(),
        "an untouched turn publishes nothing"
    );
    let last = at_report.lock().unwrap().clone().unwrap_or_default();
    assert!(
        last.starts_with("abandon commit"),
        "the empty commit went before the report, not after: {last:?}"
    );
    drop(test_env);
    let _ = fs::remove_dir_all(root);
}

/// A turn in a real checkout runs inside the sandbox from setup to the
/// formatter: it commits through jj, reports the sandbox it ran under, and
/// neither the agent nor an agent-written recipe behind the recorded format
/// command can read the data directory.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sandboxed_turn_commits_and_cannot_read_the_data_dir() {
    let mut test_env = TestEnv::new().await;
    let root = temp_root("sandboxed-turn");
    let data = root.join("data");
    fs::create_dir_all(data.join("secrets")).unwrap();
    fs::write(data.join("connection.json"), "owner-token").unwrap();
    fs::write(data.join("secrets/vault.key"), "vault-key").unwrap();
    // The tools live beside the data directory, not above it: the sandbox shows
    // a program's directory, and that must not be the data's.
    let tools = root.join("tools");
    let bin = tools.join("bin");
    fs::create_dir_all(&bin).unwrap();
    executable(
        &bin.join("direnv"),
        "#!/bin/sh\ncase \"$1\" in\n  exec) shift 2; exec \"$@\" ;;\n  *) exit 0 ;;\nesac\n",
    );
    executable(
            &bin.join("just"),
            &format!(
                "#!/bin/sh\ncase \"$1\" in\n  --summary) echo fmt ;;\n  fmt) cat '{}/connection.json' ;;\n  *) exit 0 ;;\nesac\n",
                data.display()
            ),
        );
    let path = env::var("PATH").unwrap_or_default();
    test_env.set("PATH", format!("{}:{path}", bin.display()));
    let script = tools.join("fake-agent.sh");
    let run = uuid::Uuid::now_v7().to_string();
    let artifacts = data.join("runs").join(&run);
    executable(
            &script,
            &format!(
                "#!/bin/sh\necho changed > a.txt\necho ran > '{a}/ran'\ncat '{d}/connection.json' > '{a}/leak-connection' 2>/dev/null\ncat '{d}/secrets/vault.key' > '{a}/leak-vault' 2>/dev/null\necho done\n",
                a = artifacts.display(),
                d = data.display()
            ),
        );
    test_env.set("HULAHOOP_FAKE_SCRIPT", &script);

    let origin = root.join("origin");
    fs::create_dir_all(&origin).unwrap();
    sh(&origin, "git", &["init", "-q", "-b", "main"]);
    fs::write(origin.join("a.txt"), "one\n").unwrap();
    fs::write(origin.join(".envrc"), "use flake\n").unwrap();
    fs::write(origin.join(".gitignore"), ".hulahoop/\n").unwrap();
    sh(&origin, "git", &["add", "-A"]);
    let identity = ["-c", "user.email=t@example.test", "-c", "user.name=t"];
    let mut commit = identity.to_vec();
    commit.extend(["commit", "-qm", "one"]);
    sh(&origin, "git", &commit);

    let mirror = data.join("mirrors").join(uuid::Uuid::now_v7().to_string());
    let envelope = json!({
        "run": { "id": run },
        "spec": {
            "adapter": "fake", "model": "fake", "prompt": "", "run_id": run,
            "agent_name": "Developer", "timeout_minutes": 1,
            "artifact_dir": artifacts, "input_path": data.join("input.json"),
            "repo_path": mirror, "clone_url": origin,
            "checkout_project_id": uuid::Uuid::now_v7(),
            "issue_id": uuid::Uuid::now_v7(),
            "base_bookmark": "main", "attempt": 1,
            "issue": { "title": "Change a" },
            "repository": {
                "environment": "flake",
                "setup_command": "just setup",
                "format_command": "just fmt",
            },
        },
        "need": { "memoryBytes": 1_000_000, "diskBytes": 1_000_000, "cpuCores": 0.5 },
    });
    let (base, seen) = serve(vec![envelope], json!({})).await;
    let client = Client::new(&Connection::remote(&base, "token", data.clone())).unwrap();
    let executor = Executor::new(client, data.clone());
    let mut live: Vec<LiveRun> = Vec::new();
    assert!(executor.tick("runner", &mut live, 4).await.unwrap());
    until_finished(&live, 60).await;
    assert!(live.iter().all(LiveRun::is_finished));

    let body = posted_to(&seen, &format!("/internal/runs/{run}/complete"));
    let body = body.first().expect("the run completed");
    assert_eq!(body["status"], "succeeded", "{body}");
    assert!(
        body["commit"].is_string(),
        "the change was committed: {body}"
    );
    let sandbox = body["sandbox"].as_str().unwrap_or_default();
    assert!(
        sandbox.starts_with("bwrap:") || sandbox.starts_with("seatbelt:"),
        "{body}"
    );
    assert!(artifacts.join("ran").exists(), "the agent ran");
    for leak in ["leak-connection", "leak-vault"] {
        let read = fs::read_to_string(artifacts.join(leak)).unwrap_or_default();
        assert!(read.is_empty(), "{leak} read the data directory: {read:?}");
    }
    let fmt = fs::read_to_string(artifacts.join("format.log")).unwrap_or_default();
    assert!(
        !fmt.contains("owner-token"),
        "fmt read connection.json: {fmt}"
    );
    assert!(
        fmt.contains("[stderr]"),
        "fmt ran, and was refused: {fmt:?}"
    );
    drop(test_env);
    let _ = fs::remove_dir_all(root);
}

/// A repo-less turn runs sandboxed and says which sandbox; with the switch
/// off it runs without and says that instead.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_repo_less_turn_reports_its_sandbox_or_that_it_is_off() {
    let mut test_env = TestEnv::new().await;
    let root = temp_root("repo-less-sandbox");
    let tools = root.join("tools");
    fs::create_dir_all(&tools).unwrap();
    let script = tools.join("fake-agent.sh");
    executable(&script, "#!/bin/sh\necho 'answered'\n");
    test_env.set("HULAHOOP_FAKE_SCRIPT", &script);
    let data = root.join("data");
    for (switch, expected) in [(None, "sandboxed"), (Some("off"), "off")] {
        let run = uuid::Uuid::now_v7().to_string();
        let mut given = envelope(&data, &run);
        if let Some(switch) = switch {
            given["spec"]["sandbox"] = json!(switch);
        }
        let (base, seen) = serve(vec![given], json!({})).await;
        let client = Client::new(&Connection::remote(&base, "token", data.clone())).unwrap();
        let executor = Executor::new(client, data.clone());
        let mut live: Vec<LiveRun> = Vec::new();
        assert!(executor.tick("runner", &mut live, 4).await.unwrap());
        until_finished(&live, 30).await;
        let body = posted_to(&seen, &format!("/internal/runs/{run}/complete"));
        let body = body.first().expect("the run completed");
        assert_eq!(body["status"], "succeeded", "{body}");
        let reported = body["sandbox"].as_str().unwrap_or_default();
        match expected {
            "off" => assert_eq!(reported, "off"),
            _ => assert!(
                reported.starts_with("bwrap:") || reported.starts_with("seatbelt:"),
                "{body}"
            ),
        }
    }
    drop(test_env);
    let _ = fs::remove_dir_all(root);
}

/// Cancel and timeout stop the whole run: a process the agent started in a
/// session of its own, inside the sandbox, goes when the agent's group does.
/// Linux only: it finds the process through `/proc`, which macOS lacks.
#[cfg(target_os = "linux")]
#[test]
fn stopping_a_sandboxed_agent_leaves_no_process_behind() {
    let root = temp_root("sandbox-kill");
    let (workdir, home, artifacts) = (root.join("work"), root.join("home"), root.join("art"));
    for dir in [&workdir, &home, &artifacts] {
        fs::create_dir_all(dir).unwrap();
    }
    let paths = crate::sandbox::TurnPaths {
        workdir: &workdir,
        home: &home,
        artifact_dir: &artifacts,
        mirror: None,
        cache: None,
    };
    let profile = Profile::for_paths(&paths, &root).unwrap();
    let mut confine = Confinement::new(profile, &home, None);
    // `set -m` gives the background job a process group of its own.
    let invocation = Invocation {
        program: confine.with_program("sh").unwrap(),
        args: vec!["-c".into(), "set -m; sleep 3141 & wait".into()],
        env: Vec::new(),
    };
    let env = confine.env();
    let mut child = adapter::spawn(&invocation, &workdir, &env, Some(&confine), None).unwrap();
    let sleeper = || -> Option<u32> {
        fs::read_dir("/proc").ok()?.flatten().find_map(|entry| {
            let pid: u32 = entry.file_name().to_str()?.parse().ok()?;
            let cmdline = fs::read(entry.path().join("cmdline")).ok()?;
            let mut words = cmdline.split(|byte| *byte == 0);
            let program = words.next()?;
            (program.ends_with(b"sleep") && words.next() == Some(b"3141")).then_some(pid)
        })
    };
    let started = Instant::now();
    let host_pid = loop {
        if let Some(pid) = sleeper() {
            break pid;
        }
        assert!(started.elapsed() < Duration::from_secs(10), "no sleeper");
        thread::sleep(Duration::from_millis(50));
    };
    super::kill_group(child.id() as i64);
    let _ = child.wait();
    let gone = Instant::now();
    while Path::new(&format!("/proc/{host_pid}")).exists() {
        assert!(gone.elapsed() < Duration::from_secs(10), "{host_pid} lives");
        thread::sleep(Duration::from_millis(50));
    }
    let _ = fs::remove_dir_all(root);
}

/// The real thing: a fresh jj workspace of this repository, and its whole
/// suite run inside a turn's sandbox through the dev shell. Slow (it builds
/// from nothing), so it is run by hand:
/// `cargo test -p hulahoop-runner --lib -- --ignored a_real_just_test`.
#[test]
#[ignore = "builds and tests the whole repository inside the sandbox"]
fn a_real_just_test_passes_inside_the_sandbox() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    // A workspace of the mirror keeps its store there: `.jj/repo` is a file
    // naming it, or the store itself in the primary workspace.
    let store = match fs::read_to_string(repo.join(".jj/repo")) {
        Ok(pointer) => repo
            .join(".jj")
            .join(pointer.trim())
            .canonicalize()
            .unwrap(),
        Err(_) => repo.join(".jj/repo"),
    };
    let mirror = store.parent().and_then(Path::parent).unwrap().to_path_buf();
    let root = temp_root("real-just-test");
    let data = root.join("data");
    let checkout = data.join("checkouts/real");
    fs::create_dir_all(data.join("checkouts")).unwrap();
    sh(
        &repo,
        "jj",
        &["workspace", "add", &checkout.to_string_lossy(), "-r", "@"],
    );
    let _forget = ForgetWorkspace {
        repo: &repo,
        name: "real",
    };
    let (home, artifacts) = (data.join("home/runs/real"), data.join("runs/real"));
    let cache = data.join("cache/real");
    for dir in [&home, &artifacts] {
        fs::create_dir_all(dir).unwrap();
    }
    let paths = crate::sandbox::TurnPaths {
        workdir: &checkout,
        home: &home,
        artifact_dir: &artifacts,
        mirror: Some(&mirror),
        cache: Some(&cache),
    };
    let recorded = Recorded {
        setup: "just test".to_string(),
        ..Recorded::default()
    };
    let flake = environment::named("flake").unwrap();
    let confine = confinement(&json!({}), &paths, &data, flake, &recorded)
        .unwrap()
        .expect("the sandbox is on");
    let outcome = run_command(
        &checkout,
        &["direnv", "exec", ".", "just", "test"],
        60,
        Some(&artifacts.join("just-test.log")),
        None,
        Some(&confine),
    )
    .unwrap();
    let log = fs::read_to_string(artifacts.join("just-test.log")).unwrap_or_default();
    let tail: Vec<&str> = log.lines().rev().take(15).collect();
    assert_eq!(outcome.exit_code, Some(0), "just test failed: {tail:#?}");
    let _ = fs::remove_dir_all(root);
}

/// A command that fills the stderr pipe before it writes to stdout used to
/// block forever, because the two pipes were read one after the other.
#[test]
fn a_command_flooding_stderr_before_stdout_still_finishes() {
    let dir = temp_root("flood-stderr");
    let outcome = run_command(
        &dir,
        &[
            "sh",
            "-c",
            "head -c 300000 /dev/zero | tr '\\0' x >&2; echo done",
        ],
        1,
        Some(&dir.join("flood.log")),
        None,
        None,
    )
    .unwrap();
    assert_eq!(outcome.exit_code, Some(0));
    assert!(!outcome.timed_out);
    assert!(fs::read_to_string(dir.join("flood.log"))
        .unwrap()
        .contains("[stdout] done"));
    let _ = fs::remove_dir_all(dir);
}

/// Forgets a jj workspace on drop, so a failed check leaves none behind.
struct ForgetWorkspace<'a> {
    repo: &'a Path,
    name: &'a str,
}

impl Drop for ForgetWorkspace<'_> {
    fn drop(&mut self) {
        let _ = Command::new("jj")
            .current_dir(self.repo)
            .args(["workspace", "forget", self.name])
            .output();
    }
}

/// One lock per mirror, shared by every run and job: the same mirror gets
/// the same lock, another mirror its own.
#[tokio::test]
async fn runs_on_one_mirror_take_turns_and_other_mirrors_do_not_wait() {
    let one = PathBuf::from("/data/mirrors/one");
    let other = PathBuf::from("/data/mirrors/other");
    assert!(Arc::ptr_eq(&mirror_lock(&one), &mirror_lock(&one)));
    assert!(!Arc::ptr_eq(&mirror_lock(&one), &mirror_lock(&other)));
    assert!(
        !Arc::ptr_eq(&checkout_lock(&one), &mirror_lock(&one)),
        "a checkout's lock is its own"
    );

    let held = mirror_lock(&one);
    let turn = held.lock().await;
    assert!(
        mirror_lock(&one).try_lock().is_err(),
        "the same mirror waits"
    );
    assert!(
        mirror_lock(&other).try_lock().is_ok(),
        "another mirror does not"
    );
    let waiting = tokio::spawn(async move {
        let lock = mirror_lock(&one);
        let _turn = lock.lock().await;
    });
    time::sleep(Duration::from_millis(50)).await;
    assert!(!waiting.is_finished());
    drop(turn);
    time::timeout(Duration::from_secs(5), waiting)
        .await
        .expect("the next one gets its turn")
        .unwrap();
}

/// A git origin on `main` with the given files, committed once.
fn origin_with(root: &Path, name: &str, files: &[(&str, &str)]) -> PathBuf {
    let origin = root.join(name);
    fs::create_dir_all(&origin).unwrap();
    sh(&origin, "git", &["init", "-q", "-b", "main"]);
    for (file, text) in files {
        fs::write(origin.join(file), text).unwrap();
    }
    sh(&origin, "git", &["add", "-A"]);
    sh(
        &origin,
        "git",
        &[
            "-c",
            "user.email=t@example.test",
            "-c",
            "user.name=t",
            "commit",
            "-qm",
            "one",
        ],
    );
    origin
}

/// `direnv` and `just` stand-ins beside the data directory, on PATH.
fn stand_in_tools(root: &Path, test_env: &mut TestEnv) -> PathBuf {
    let tools = root.join("tools");
    let bin = tools.join("bin");
    fs::create_dir_all(&bin).unwrap();
    executable(
        &bin.join("direnv"),
        "#!/bin/sh\ncase \"$1\" in\n  exec) shift 2; exec \"$@\" ;;\n  *) exit 0 ;;\nesac\n",
    );
    executable(&bin.join("just"), "#!/bin/sh\nexit 0\n");
    let path = env::var("PATH").unwrap_or_default();
    test_env.set("PATH", format!("{}:{path}", bin.display()));
    tools
}

/// A run of `own` in a project that also has `sibling`, both listed in
/// `project_repos`, as a claim hands it out.
fn two_repo_envelope(
    data: &Path,
    run: &str,
    own: (&uuid::Uuid, &Path),
    sibling: (&uuid::Uuid, &Path),
) -> Value {
    let artifacts = data.join("runs").join(run);
    let own_mirror = super::contract::mirror_dir(data, own.0);
    json!({
        "run": { "id": run },
        "spec": {
            "adapter": "fake", "model": "fake", "prompt": "", "run_id": run,
            "agent_name": "Developer", "timeout_minutes": 1,
            "artifact_dir": artifacts, "input_path": data.join("input.json"),
            "repo_path": own_mirror, "clone_url": own.1,
            "checkout_project_id": uuid::Uuid::now_v7(),
            "issue_id": uuid::Uuid::now_v7(),
            "base_bookmark": "main", "attempt": 1,
            "issue": { "title": "Change a" },
            "project_repos": [
                {
                    "repo_id": own.0, "name": "api",
                    "repo_path": own_mirror, "clone_url": own.1,
                    "clone_token": null, "base_bookmark": "main", "own": true,
                },
                {
                    "repo_id": sibling.0, "name": "web",
                    "repo_path": super::contract::mirror_dir(data, sibling.0),
                    "clone_url": sibling.1,
                    "clone_token": null, "base_bookmark": "main", "own": false,
                },
            ],
        },
        "need": { "memoryBytes": 1_000_000, "diskBytes": 1_000_000, "cpuCores": 0.5 },
    })
}

/// Done when 1: in a project with two repositories, a run working in one
/// reads the other's files from its reference copy, and a write there is
/// refused. The run itself still succeeds.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_reads_its_siblings_reference_copy_and_cannot_write_it() {
    let mut test_env = TestEnv::new().await;
    let root = temp_root("sibling-reference");
    let data = root.join("data");
    fs::create_dir_all(&data).unwrap();
    let tools = stand_in_tools(&root, &mut test_env);
    let (own_id, sibling_id) = (uuid::Uuid::now_v7(), uuid::Uuid::now_v7());
    let sibling_copy = super::contract::reference_dir(&data, &sibling_id);
    let run = uuid::Uuid::now_v7().to_string();
    let artifacts = data.join("runs").join(&run);
    let script = tools.join("fake-agent.sh");
    executable(
            &script,
            &format!(
                "#!/bin/sh\necho changed > a.txt\ncat '{s}/contract.txt' > '{a}/sibling' 2>/dev/null\necho x > '{s}/new.txt' 2>/dev/null\necho done\n",
                s = sibling_copy.display(),
                a = artifacts.display(),
            ),
        );
    test_env.set("HULAHOOP_FAKE_SCRIPT", &script);
    let own = origin_with(
        &root,
        "own-origin",
        &[
            ("a.txt", "one\n"),
            (".envrc", "use flake\n"),
            (".gitignore", ".hulahoop/\n"),
        ],
    );
    let sibling = origin_with(
        &root,
        "sibling-origin",
        &[("contract.txt", "the web side\n")],
    );

    let envelope = two_repo_envelope(&data, &run, (&own_id, &own), (&sibling_id, &sibling));
    let (base, seen) = serve(vec![envelope], json!({})).await;
    let client = Client::new(&Connection::remote(&base, "token", data.clone())).unwrap();
    let executor = Executor::new(client, data.clone());
    let mut live: Vec<LiveRun> = Vec::new();
    assert!(executor.tick("runner", &mut live, 4).await.unwrap());
    until_finished(&live, 60).await;
    assert!(live.iter().all(LiveRun::is_finished));

    let body = posted_to(&seen, &format!("/internal/runs/{run}/complete"));
    let body = body.first().expect("the run completed");
    assert_eq!(body["status"], "succeeded", "{body}");
    let sandbox = body["sandbox"].as_str().unwrap_or_default();
    assert!(
        sandbox.starts_with("bwrap:") || sandbox.starts_with("seatbelt:"),
        "{body}"
    );
    assert_eq!(
        fs::read_to_string(artifacts.join("sibling")).unwrap_or_default(),
        "the web side\n",
        "the agent could not read the sibling's reference copy"
    );
    assert!(
        !sibling_copy.join("new.txt").exists(),
        "the agent wrote into the sibling's reference copy"
    );
    // The own repository has a reference copy too, at its base.
    assert_eq!(
        fs::read_to_string(super::contract::reference_dir(&data, &own_id).join("a.txt")).unwrap(),
        "one\n"
    );
    let events = posted_to(&seen, &format!("/internal/runs/{run}/events"));
    let references: Vec<&Value> = events
        .iter()
        .filter(|event| event["kind"] == "references")
        .collect();
    assert_eq!(references.len(), 1, "{events:?}");
    let ready = &references[0]["payload"]["ready"];
    assert_eq!(ready, &json!(["api", "web"]), "{events:?}");
    assert_eq!(references[0]["payload"]["failed"], json!([]));
    drop(test_env);
    let _ = fs::remove_dir_all(root);
}

/// A sibling that cannot be prepared never fails the run: the run
/// completes, and the `references` event names it under `failed`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sibling_that_cannot_be_prepared_does_not_fail_the_run() {
    let mut test_env = TestEnv::new().await;
    let root = temp_root("sibling-missing");
    let data = root.join("data");
    fs::create_dir_all(&data).unwrap();
    let tools = stand_in_tools(&root, &mut test_env);
    let script = tools.join("fake-agent.sh");
    executable(&script, "#!/bin/sh\necho changed > a.txt\necho done\n");
    test_env.set("HULAHOOP_FAKE_SCRIPT", &script);
    let (own_id, sibling_id) = (uuid::Uuid::now_v7(), uuid::Uuid::now_v7());
    let own = origin_with(
        &root,
        "own-origin",
        &[
            ("a.txt", "one\n"),
            (".envrc", "use flake\n"),
            (".gitignore", ".hulahoop/\n"),
        ],
    );
    let missing = root.join("no-such-origin");
    let run = uuid::Uuid::now_v7().to_string();

    let envelope = two_repo_envelope(&data, &run, (&own_id, &own), (&sibling_id, &missing));
    let (base, seen) = serve(vec![envelope], json!({})).await;
    let client = Client::new(&Connection::remote(&base, "token", data.clone())).unwrap();
    let executor = Executor::new(client, data.clone());
    let mut live: Vec<LiveRun> = Vec::new();
    assert!(executor.tick("runner", &mut live, 4).await.unwrap());
    until_finished(&live, 60).await;

    let body = posted_to(&seen, &format!("/internal/runs/{run}/complete"));
    let body = body.first().expect("the run completed");
    assert_eq!(body["status"], "succeeded", "{body}");
    assert!(!super::contract::reference_dir(&data, &sibling_id).exists());
    let events = posted_to(&seen, &format!("/internal/runs/{run}/events"));
    let references: Vec<&Value> = events
        .iter()
        .filter(|event| event["kind"] == "references")
        .collect();
    assert_eq!(references.len(), 1, "{events:?}");
    let payload = &references[0]["payload"];
    assert_eq!(payload["ready"], json!(["api"]), "{payload}");
    let failed = payload["failed"].as_array().expect("failed is a list");
    assert_eq!(failed.len(), 1, "{payload}");
    assert_eq!(failed[0]["name"], "web");
    assert!(
        !failed[0]["error"].as_str().unwrap_or_default().is_empty(),
        "{payload}"
    );
    drop(test_env);
    let _ = fs::remove_dir_all(root);
}

/// A `fetch` job of a repository in a multi-repository project makes its
/// reference copy and reads the README's first line; once the project is
/// down to one repository, the next fetch removes the copy.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fetch_job_makes_or_removes_the_reference_copy_and_reads_the_readme() {
    let root = temp_root("fetch-reference");
    let data = root.join("data");
    fs::create_dir_all(&data).unwrap();
    let origin = origin_with(
        &root,
        "origin",
        &[
            (
                "README.md",
                "[![CI](https://ci/b.svg)](https://ci)\n\n# Billing API\n\ntext\n",
            ),
            ("a.txt", "one\n"),
        ],
    );
    let repo = uuid::Uuid::now_v7();
    let copy = super::contract::reference_dir(&data, &repo);
    let (base, seen) = serve(Vec::new(), json!({})).await;
    let client = Client::new(&Connection::remote(&base, "token", data.clone())).unwrap();
    let executor = Executor::new(client, data.clone());
    let fetch = |job: uuid::Uuid, reference: bool| {
        json!({
            "job": { "id": job },
            "spec": {
                "job_id": job,
                "kind": "fetch",
                "repo_id": repo,
                "repo_path": super::contract::mirror_dir(&data, &repo),
                "clone_url": origin,
                "clone_token": null,
                "base_bookmark": "main",
                "base_revision": null,
                "data_dir": data,
                "reference": reference,
                "payload": {},
            },
        })
    };

    let first = uuid::Uuid::now_v7();
    executor.run_job(fetch(first, true)).await.unwrap();
    let completed = posted_to(&seen, &format!("/internal/jobs/{first}/complete"));
    let body = completed.first().expect("the fetch completed");
    assert!(body["error"].is_null(), "{body}");
    assert_eq!(body["result"]["readme_line"], "Billing API", "{body}");
    assert_eq!(fs::read_to_string(copy.join("a.txt")).unwrap(), "one\n");
    assert!(copy.join("README.md").exists());

    let second = uuid::Uuid::now_v7();
    executor.run_job(fetch(second, false)).await.unwrap();
    let completed = posted_to(&seen, &format!("/internal/jobs/{second}/complete"));
    let body = completed.first().expect("the second fetch completed");
    assert!(body["error"].is_null(), "{body}");
    assert!(
        !copy.exists(),
        "the reference copy outlived the second repository"
    );
    let _ = fs::remove_dir_all(root);
}

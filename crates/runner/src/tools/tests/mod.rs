//! Acceptance tests for the tools a run is handed (`crate::tools`): the MCP
//! settings file, the `hulahoop` skill, the argv that loads both, the check
//! the runner makes before it starts the agent, and the parsers behind
//! `hulahoop doctor`'s `tools` lines.
//!
//! They live in a file of their own, like `sandbox_tests.rs`, and fix the
//! contract the task's plan names (see "Contracts" there).

use crate::adapter;
use crate::adapter::invocation;
use crate::tools::{self, RunTools, SkillFiles};
use hulahoop_core::Adapter;
use serde_json::{json, Value};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::{env, fs};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener as AsyncTcpListener;

const URL: &str = "http://127.0.0.1:4123/mcp";
const TOKEN: &str = "hrt_0123456789abcdef_run_token";
const SKILL: &str = "---\nname: hulahoop\ndescription: test copy\n---\n\nUse `record_verdict`.\n";

pub(crate) fn temp_home(tag: &str) -> PathBuf {
    let home = env::temp_dir().join(format!("hulahoop-tools-{tag}-{}", uuid::Uuid::now_v7()));
    fs::create_dir_all(&home).unwrap();
    home.canonicalize().unwrap()
}

pub(crate) fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                found.push(path);
            }
        }
    }
    found
}

fn hulahoop_entry(settings: &str) -> Value {
    let parsed: Value = serde_json::from_str(settings)
        .unwrap_or_else(|e| panic!("the settings are not JSON ({e}): {settings}"));
    parsed["mcpServers"][tools::SERVER_NAME].clone()
}

// --- Settings (R1) -----------------------------------------------------------

/// The file names the `hulahoop` server with the address written as it is
/// (Pi does not expand a variable in `url`) and the token only as a variable.
#[test]
fn the_settings_name_the_server_with_a_literal_address_and_no_token() {
    assert_eq!(tools::SERVER_NAME, "hulahoop");
    let settings = tools::settings(URL);
    let entry = hulahoop_entry(&settings);
    assert_eq!(entry["type"], "http", "{settings}");
    assert_eq!(entry["url"], URL, "{settings}");
    assert_eq!(
        entry["headers"]["Authorization"], "Bearer ${HULAHOOP_MCP_TOKEN}",
        "{settings}"
    );
    // Pi's codemode is off under --no-extensions: the tools must be direct.
    assert_eq!(entry["exposure"], "direct", "{settings}");
    assert!(!settings.contains("hrt_"), "{settings}");
}

/// Every file `write` leaves in the run home: where it is, what it holds, and
/// that none of them carries a token.
#[test]
fn write_lays_out_the_settings_and_the_skill_in_the_run_home() {
    let home = temp_home("write-pi");
    let written: RunTools = tools::write(&home, Adapter::Pi, URL, Some(SKILL)).unwrap();
    let skill = written
        .skill
        .as_ref()
        .expect("a run's tools carry the skill");
    let dir = home.join(".hulahoop-tools");
    assert_eq!(written.mcp_config, dir.join("mcp.json"));
    assert_eq!(skill.plugin_dir, dir);
    assert_eq!(
        fs::read_to_string(&written.mcp_config).unwrap(),
        tools::settings(URL)
    );
    // The skill, byte for byte, where Pi's --skill and Claude Code's plugin
    // directory both find it.
    assert_eq!(
        fs::read_to_string(dir.join("skills/hulahoop/SKILL.md")).unwrap(),
        SKILL
    );
    assert_eq!(
        fs::read_to_string(skill.dir.join("SKILL.md")).unwrap(),
        SKILL,
        "--skill points at the directory holding SKILL.md"
    );
    let plugin: Value =
        serde_json::from_str(&fs::read_to_string(dir.join(".claude-plugin/plugin.json")).unwrap())
            .unwrap();
    assert_eq!(plugin["name"], "hulahoop");
    // No plugin-named second server for Claude Code.
    assert!(!dir.join(".mcp.json").exists());
    // Pi reads its settings from the home, not from a flag.
    assert_eq!(
        fs::read_to_string(home.join(".pi/agent/mcp.json")).unwrap(),
        tools::pi_settings(URL)
    );
    for file in files_under(&home) {
        let text = fs::read_to_string(&file).unwrap();
        assert!(!text.contains("hrt_"), "{} holds a token", file.display());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&file).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "{} is {mode:o}", file.display());
        }
    }
    let _ = fs::remove_dir_all(home);
}

#[test]
fn only_pi_gets_settings_in_its_own_home_directory() {
    let home = temp_home("write-claude");
    let written = tools::write(&home, Adapter::ClaudeCode, URL, Some(SKILL)).unwrap();
    assert!(written.mcp_config.is_file());
    assert!(!home.join(".pi").exists(), "a Claude Code run has no .pi");
    let _ = fs::remove_dir_all(home);
}

// --- Argv (R2, R3, R7) -------------------------------------------------------

fn run_tools() -> RunTools {
    RunTools {
        mcp_config: PathBuf::from("/runs/home/.hulahoop-tools/mcp.json"),
        skill: Some(SkillFiles {
            dir: PathBuf::from("/runs/home/.hulahoop-tools/skills/hulahoop"),
            plugin_dir: PathBuf::from("/runs/home/.hulahoop-tools"),
        }),
    }
}

fn skill_of(tools: &RunTools) -> &SkillFiles {
    tools.skill.as_ref().expect("a run's tools carry the skill")
}

fn follows(args: &[String], flag: &str) -> Option<String> {
    let at = args.iter().position(|arg| arg == flag)?;
    args.get(at + 1).cloned()
}

/// Pi loads its built-in MCP and the skill, and still nothing of the user's.
#[test]
fn pi_starts_with_its_mcp_and_the_skill() {
    let file = Path::new("/tmp/system-prompt.md");
    let tools = run_tools();
    let pi = invocation(Adapter::Pi, "anthropic/x", file, "go", Some(&tools), None).unwrap();
    assert_eq!(follows(&pi.args, "-e").as_deref(), Some("builtin:mcp"));
    assert_eq!(
        follows(&pi.args, "--skill"),
        Some(skill_of(&tools).dir.to_string_lossy().to_string())
    );
    for flag in [
        "--no-extensions",
        "--no-context-files",
        "--no-prompt-templates",
        "--no-themes",
    ] {
        assert!(pi.args.iter().any(|arg| arg == flag), "pi lacks {flag}");
    }
    assert!(
        !pi.args.iter().any(|arg| arg == "--mcp-config"),
        "Pi 1.5.2 has no --mcp-config"
    );
    assert_eq!(pi.args.last().map(String::as_str), Some("go"));
}

/// Without tools (a job, or the fake adapter without a token) the argv is
/// what it was before this task.
#[test]
fn without_tools_the_argv_is_unchanged() {
    let file = Path::new("/tmp/system-prompt.md");
    let pi = invocation(Adapter::Pi, "anthropic/x", file, "go", None, None).unwrap();
    let expected: Vec<String> = [
        "-p",
        "--mode",
        "json",
        "--no-session",
        "--no-extensions",
        "--no-context-files",
        "--no-prompt-templates",
        "--no-themes",
        "--model",
        "anthropic/x",
        "--approve",
        "--system-prompt",
        "/tmp/system-prompt.md",
        "go",
    ]
    .iter()
    .map(|arg| arg.to_string())
    .collect();
    assert_eq!(pi.args, expected);

    let claude = invocation(Adapter::ClaudeCode, "sonnet", file, "go", None, None).unwrap();
    for absent in ["--mcp-config", "--plugin-dir", "--skill"] {
        assert!(!claude.args.iter().any(|arg| arg == absent), "{absent}");
    }
    assert!(!claude
        .args
        .iter()
        .any(|arg| arg.starts_with("--allowedTools")));
    assert!(claude.args.iter().any(|arg| arg == "--strict-mcp-config"));

    let tools = run_tools();
    let fake_without = invocation(Adapter::Fake, "fake", file, "go", None, None).unwrap();
    let fake_with = invocation(Adapter::Fake, "fake", file, "go", Some(&tools), None).unwrap();
    assert_eq!(fake_without.args, fake_with.args);
}

/// Claude Code gets only Hulahoop's server, the skill as a plugin, and the
/// tools allowed without a prompt.
#[test]
fn claude_starts_with_the_settings_the_skill_and_the_tools_allowed() {
    let file = Path::new("/tmp/system-prompt.md");
    let tools = run_tools();
    let claude = invocation(
        Adapter::ClaudeCode,
        "sonnet",
        file,
        "go",
        Some(&tools),
        None,
    )
    .unwrap();
    assert!(claude.args.iter().any(|arg| arg == "--strict-mcp-config"));
    assert_eq!(
        follows(&claude.args, "--mcp-config"),
        Some(tools.mcp_config.to_string_lossy().to_string())
    );
    assert_eq!(
        follows(&claude.args, "--plugin-dir"),
        Some(skill_of(&tools).plugin_dir.to_string_lossy().to_string())
    );
    // Variadic: one argument with `=`, or it would swallow the message.
    assert!(
        claude
            .args
            .iter()
            .any(|arg| arg == "--allowedTools=mcp__hulahoop"),
        "{:?}",
        claude.args
    );
    assert_eq!(
        follows(&claude.args, "--setting-sources").as_deref(),
        Some("project,local")
    );
    assert_eq!(claude.args.last().map(String::as_str), Some("go"));
}

// --- The check before the agent starts (R6) ---------------------------------

pub(crate) type Seen = Arc<Mutex<Vec<(String, Value)>>>;

/// One endpoint answering every POST with `status` and `reply`; keeps each
/// request's head and body.
pub(crate) async fn endpoint(status: u16, reply: Value) -> (String, Seen) {
    let listener = AsyncTcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let seen: Seen = Arc::default();
    let kept = seen.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let (kept, reply) = (kept.clone(), reply.clone());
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
                kept.lock()
                    .unwrap()
                    .push((head, serde_json::from_str(&body).unwrap_or(Value::Null)));
                let text = reply.to_string();
                let response = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                    text.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
            });
        }
    });
    (url, seen)
}

pub(crate) fn listed(names: &[&str]) -> Value {
    let tools: Vec<Value> = names.iter().map(|name| json!({ "name": name })).collect();
    json!({ "jsonrpc": "2.0", "id": 1, "result": { "tools": tools } })
}

#[tokio::test]
async fn the_check_passes_when_the_endpoint_lists_record_verdict() {
    let (url, seen) = endpoint(200, listed(&["read_task", "record_verdict"])).await;
    let http = reqwest::Client::new();
    assert_eq!(
        tools::check(&http, &url, TOKEN, tools::VERDICT_TOOL).await,
        Ok(())
    );
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1, "one call");
    let (head, body) = &seen[0];
    assert!(head.starts_with("POST /mcp "), "{head}");
    assert!(
        head.to_ascii_lowercase().contains(&format!(
            "authorization: bearer {}",
            TOKEN.to_ascii_lowercase()
        )),
        "the run token is the bearer: {head}"
    );
    assert_eq!(body["jsonrpc"], "2.0");
    assert_eq!(body["method"], "tools/list");
}

#[tokio::test]
async fn the_check_fails_with_a_short_reason_and_never_the_token() {
    let http = reqwest::Client::new();

    let (url, _) = endpoint(401, json!({ "error": "no" })).await;
    let reason = tools::check(&http, &url, TOKEN, tools::VERDICT_TOOL)
        .await
        .unwrap_err();
    assert!(reason.contains("401"), "{reason}");
    assert!(!reason.contains(TOKEN), "{reason}");

    let (url, _) = endpoint(200, listed(&["read_task"])).await;
    let reason = tools::check(&http, &url, TOKEN, tools::VERDICT_TOOL)
        .await
        .unwrap_err();
    assert!(reason.contains("record_verdict"), "{reason}");
    assert!(!reason.contains(TOKEN), "{reason}");

    // A port nothing listens on.
    let closed = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let url = format!("http://127.0.0.1:{closed}/mcp");
    let reason = tools::check(&http, &url, TOKEN, tools::VERDICT_TOOL)
        .await
        .unwrap_err();
    assert!(!reason.is_empty());
    assert!(!reason.contains(TOKEN), "{reason}");
    assert!(!reason.contains('\n'), "one short sentence: {reason}");
}

/// The server matches this phrase to file the run as a host failure.
#[test]
fn the_unreachable_phrase_is_the_one_the_server_matches() {
    assert_eq!(tools::UNREACHABLE, "could not reach Hulahoop's tools");
}

// --- Doctor's parsers (R8) ---------------------------------------------------

/// `pi mcp list --json` as Pi 1.5.2 prints it.
const PI_FAILED: &str = r#"{
  "servers": [
    {
      "name": "hulahoop",
      "scope": "global",
      "source": "/tmp/x/.pi/agent/mcp.json",
      "enabled": true,
      "exposure": "direct",
      "transport": "http://127.0.0.1:9/mcp",
      "state": "failed",
      "tools": [],
      "error": "ECONNREFUSED: Unable to connect. Is the computer able to access the url?"
    }
  ],
  "errors": []
}"#;

#[test]
fn pi_list_output_is_parsed() {
    let connected = json!({
        "servers": [{
            "name": "hulahoop", "state": "connected", "exposure": "direct",
            "tools": [{"name": "read_task"}, {"name": "record_verdict"}, {"name": "ask_question"}],
        }],
        "errors": [],
    })
    .to_string();
    assert_eq!(tools::parse_pi_mcp_list(&connected), Ok(3));

    let reason = tools::parse_pi_mcp_list(PI_FAILED).unwrap_err();
    assert!(reason.contains("ECONNREFUSED"), "{reason}");

    let missing = json!({ "servers": [], "errors": ["mcp.json: bad entry"] }).to_string();
    assert_eq!(
        tools::parse_pi_mcp_list(&missing),
        Err("mcp.json: bad entry".to_string())
    );
    let other = json!({
        "servers": [{ "name": "other", "state": "connected", "tools": [] }],
        "errors": [],
    })
    .to_string();
    assert!(tools::parse_pi_mcp_list(&other).is_err());
    assert!(tools::parse_pi_mcp_list("not json").is_err());
}

/// `claude mcp list` as Claude Code 2.1.322 prints it.
#[test]
fn claude_list_output_is_parsed() {
    let connected =
        "Checking MCP server health…\n\nhulahoop: http://127.0.0.1:4000/mcp (HTTP) - ✔ Connected\n";
    assert_eq!(tools::parse_claude_mcp_list(connected), Ok(()));

    let failed = "Checking MCP server health…\n\nhulahoop: http://127.0.0.1:9/mcp (HTTP) - ✘ Failed to connect — ECONNREFUSED: Unable to connect. Is the computer able to access the url?\n";
    let reason = tools::parse_claude_mcp_list(failed).unwrap_err();
    assert!(reason.contains("Failed to connect"), "{reason}");
    assert!(reason.contains("ECONNREFUSED"), "{reason}");
    assert!(
        !reason.contains("hulahoop:"),
        "the text after ` - `: {reason}"
    );

    let missing = "Checking MCP server health…\n\nother: http://x (HTTP) - ✔ Connected\n";
    assert_eq!(
        tools::parse_claude_mcp_list(missing),
        Err("claude listed no hulahoop server".to_string())
    );
}

// --- The opening message (R5) ------------------------------------------------

/// The opening message speaks of the tools, not of a last line.
#[test]
fn the_opening_message_ends_the_turn_through_the_tools() {
    let input = Path::new("/data/runs/x/input.json");
    let work = Path::new("/data/checkouts/x");
    for message in [
        adapter::message_for("Developer", input, work),
        adapter::scratch_message_for("Developer", input, work),
    ] {
        assert!(
            message.contains("through Hulahoop's tools, as your instructions say"),
            "{message}"
        );
        assert!(
            !message.contains("the line your instructions ask for"),
            "{message}"
        );
    }
}

// --- Lumi's tools: the endpoint without the skill (P9) -----------------------

fn lumi_tools() -> RunTools {
    RunTools {
        mcp_config: PathBuf::from("/lumi/home/.hulahoop-tools/mcp.json"),
        skill: None,
    }
}

/// Lumi's harness reaches the tools but is handed no `hulahoop` skill: that
/// skill speaks of a run's turn, which a question has not.
#[test]
fn lumi_tools_give_the_mcp_flags_and_no_skill() {
    let file = Path::new("/tmp/system-prompt.md");
    let tools = lumi_tools();
    let pi = invocation(Adapter::Pi, "anthropic/x", file, "go", Some(&tools), None).unwrap();
    assert_eq!(follows(&pi.args, "-e").as_deref(), Some("builtin:mcp"));
    assert!(!pi.args.iter().any(|arg| arg == "--skill"), "{:?}", pi.args);
    assert_eq!(pi.args.last().map(String::as_str), Some("go"));

    let claude = invocation(
        Adapter::ClaudeCode,
        "sonnet",
        file,
        "go",
        Some(&tools),
        None,
    )
    .unwrap();
    assert_eq!(
        follows(&claude.args, "--mcp-config"),
        Some(tools.mcp_config.to_string_lossy().to_string())
    );
    assert!(claude
        .args
        .iter()
        .any(|arg| arg == "--allowedTools=mcp__hulahoop"));
    for absent in ["--plugin-dir", "--skill"] {
        assert!(
            !claude.args.iter().any(|arg| arg == absent),
            "{absent} in {:?}",
            claude.args
        );
    }
    assert_eq!(claude.args.last().map(String::as_str), Some("go"));
}

/// A run's argv, with its skill, is what it was before Lumi had tools.
#[test]
fn a_runs_argv_is_unchanged_byte_for_byte() {
    let file = Path::new("/tmp/system-prompt.md");
    let tools = run_tools();
    let pi = invocation(Adapter::Pi, "anthropic/x", file, "go", Some(&tools), None).unwrap();
    assert_eq!(pi.args.join(" "), "-p --mode json --no-session --no-extensions --no-context-files --no-prompt-templates --no-themes -e builtin:mcp --skill /runs/home/.hulahoop-tools/skills/hulahoop --model anthropic/x --approve --system-prompt /tmp/system-prompt.md go");
    let claude = invocation(
        Adapter::ClaudeCode,
        "sonnet",
        file,
        "go",
        Some(&tools),
        None,
    )
    .unwrap();
    assert_eq!(claude.args.join(" "), "-p --output-format stream-json --verbose --model sonnet --setting-sources project,local --strict-mcp-config --mcp-config /runs/home/.hulahoop-tools/mcp.json --plugin-dir /runs/home/.hulahoop-tools --allowedTools=mcp__hulahoop --append-system-prompt-file /tmp/system-prompt.md --permission-mode bypassPermissions --dangerously-skip-permissions --disallowedTools=Monitor,CronCreate,ScheduleWakeup go");
}

/// Without a skill, `write` leaves the settings and nothing of the plugin.
#[test]
fn write_without_a_skill_leaves_only_the_settings() {
    for adapter in [Adapter::Pi, Adapter::ClaudeCode] {
        let home = temp_home("write-no-skill");
        let written = tools::write(&home, adapter, URL, None).unwrap();
        assert!(written.skill.is_none());
        assert_eq!(
            fs::read_to_string(&written.mcp_config).unwrap(),
            tools::settings(URL)
        );
        let dir = home.join(".hulahoop-tools");
        assert!(
            !dir.join(".claude-plugin/plugin.json").exists(),
            "{adapter:?}"
        );
        assert!(!dir.join("skills").exists(), "{adapter:?}");
        let pi_settings = home.join(".pi/agent/mcp.json");
        assert_eq!(pi_settings.is_file(), adapter == Adapter::Pi, "{adapter:?}");
        for file in files_under(&home) {
            assert_ne!(file.file_name().unwrap(), "SKILL.md", "{}", file.display());
        }
        let _ = fs::remove_dir_all(home);
    }
}

/// The check asks for the tool its caller needs: a run needs
/// `record_verdict`, Lumi `read_task`.
#[tokio::test]
async fn the_check_asks_for_the_tool_its_caller_needs() {
    let http = reqwest::Client::new();
    let (url, _) = endpoint(200, listed(&["list_tasks", "read_task"])).await;
    assert_eq!(tools::check(&http, &url, TOKEN, "read_task").await, Ok(()));
    let reason = tools::check(&http, &url, TOKEN, tools::VERDICT_TOOL)
        .await
        .unwrap_err();
    assert!(reason.contains("record_verdict"), "{reason}");

    let (url, _) = endpoint(200, listed(&["record_verdict"])).await;
    let reason = tools::check(&http, &url, TOKEN, "read_task")
        .await
        .unwrap_err();
    assert!(reason.contains("read_task"), "{reason}");
    assert!(!reason.contains(TOKEN), "{reason}");
}

/// Pi's own settings wait 300 s for a tool, longer than `ask_for_build_room`
/// holds; the run's settings file, which Claude Code reads, is unchanged.
#[test]
fn pis_settings_outlast_the_wait_for_build_room() {
    let home = temp_home("pi-timeout");
    tools::write(&home, Adapter::Pi, URL, Some(SKILL)).unwrap();
    let pi = fs::read_to_string(home.join(".pi/agent/mcp.json")).unwrap();
    assert_eq!(hulahoop_entry(&pi)["timeout"], 300, "{pi}");
    let run = fs::read_to_string(home.join(".hulahoop-tools/mcp.json")).unwrap();
    assert!(hulahoop_entry(&run).get("timeout").is_none(), "{run}");
    let pi_entry = hulahoop_entry(&tools::pi_settings(URL));
    assert_eq!(pi_entry["url"], URL);
    assert_eq!(pi_entry["timeout"], 300);
    let _ = fs::remove_dir_all(home);
}

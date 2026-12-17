//! Hulahoop's tools, handed to a run: the MCP settings that name the server's
//! endpoint, the `hulahoop` skill that says when to use which tool, and the
//! check that the endpoint answers before an agent is started on it. `hulahoop
//! doctor` uses the same settings to make each harness connect.
//!
//! The settings carry the address as written and the token only as
//! `${HULAHOOP_MCP_TOKEN}`: Pi expands a variable in `headers` but not in
//! `url`, and the token lives in the agent's environment, never in a file.

use crate::exec::write_private_file;
use crate::vcs::output_within;
use anyhow::{Context, Result};
use hulahoop_core::Adapter;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use std::{env, fs};

/// The MCP server's name in every settings file, and so the prefix of its
/// tools in Claude Code (`mcp__hulahoop__<tool>`).
pub const SERVER_NAME: &str = "hulahoop";

/// The phrase a person reads when the run's tools could not be reached. The
/// server decides from the run's `tools_unreachable` kind, not from it.
pub const UNREACHABLE: &str = "could not reach Hulahoop's tools";

/// A run's error when its tools cannot be reached, for the person reading
/// the run card.
pub fn unreachable_error(reason: &str) -> String {
    format!(
        "the run {UNREACHABLE}: {reason}. The agent was not started, so nothing was spent \
         and the task stays where it is. Check that the server is up (`hulahoop doctor`) \
         and retry."
    )
}

/// The one tool a run cannot end its turn without.
pub const VERDICT_TOOL: &str = "record_verdict";

/// How long the runner waits for the endpoint before it gives up on the run.
const CHECK_TIMEOUT: Duration = Duration::from_secs(10);

/// How long doctor waits for one harness command.
const PROBE_TIMEOUT: Duration = Duration::from_secs(60);

/// The directory in the run home that holds the settings and the plugin.
const TOOLS_DIR: &str = ".hulahoop-tools";

/// Where a run's tools were written, for the harness's argv.
pub struct RunTools {
    /// The MCP settings file (Claude Code's `--mcp-config`).
    pub mcp_config: PathBuf,
    /// The `hulahoop` skill, when the harness is handed one.
    pub skill: Option<SkillFiles>,
}

impl RunTools {
    /// `flag` and the skill's `path`, for the argv; nothing without a skill.
    pub fn skill_args(&self, flag: &str, path: fn(&SkillFiles) -> &PathBuf) -> Vec<String> {
        self.skill
            .iter()
            .flat_map(|skill| [flag.to_string(), path(skill).to_string_lossy().to_string()])
            .collect()
    }
}

/// Where the `hulahoop` skill was written.
pub struct SkillFiles {
    /// The directory holding `SKILL.md` (Pi's `--skill`).
    pub dir: PathBuf,
    /// A one-skill plugin (Claude Code's `--plugin-dir`).
    pub plugin_dir: PathBuf,
}

/// The `hulahoop` entry of the settings, for `url`.
fn server_entry(url: &str) -> Value {
    json!({
        "type": "http",
        "url": url,
        "headers": { "Authorization": "Bearer ${HULAHOOP_MCP_TOKEN}" },
        // Pi's default exposure needs its codemode extension, which a run
        // starts without.
        "exposure": "direct",
        "description": "Hulahoop tasks: read the task and end this run's turn.",
    })
}

/// The settings file's text for `url`. Never contains a token.
pub fn settings(url: &str) -> String {
    let settings = json!({ "mcpServers": { SERVER_NAME: server_entry(url) } });
    serde_json::to_string_pretty(&settings).unwrap_or_default()
}

/// Pi's own `mcp.json`: the settings, with a tool call allowed 300 s, longer
/// than `ask_for_build_room` holds it while the run waits for build room.
pub fn pi_settings(url: &str) -> String {
    let mut entry = server_entry(url);
    entry["timeout"] = json!(300);
    let settings = json!({ "mcpServers": { SERVER_NAME: entry } });
    serde_json::to_string_pretty(&settings).unwrap_or_default()
}

fn plugin_manifest() -> String {
    let manifest = json!({
        "name": SERVER_NAME,
        "version": "0.1.0",
        "description": "Hulahoop's guidance for using its tools inside a run.",
    });
    serde_json::to_string_pretty(&manifest).unwrap_or_default()
}

/// Writes one owner-only file, creating its directory.
fn write_file(path: &Path, contents: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    write_private_file(path, contents).with_context(|| format!("writing {}", path.display()))
}

/// Writes the settings into `home`, and the plugin manifest and the skill
/// when there is one; for Pi also `.pi/agent/mcp.json`, which is where Pi
/// reads its servers. Call it after the home is seeded: seeding empties
/// `.pi/agent`.
///
/// The plugin directory has no `.mcp.json`, so Claude Code does not register
/// a second, plugin-named server beside the one the settings name.
pub fn write(home: &Path, adapter: Adapter, url: &str, skill: Option<&str>) -> Result<RunTools> {
    let dir = home.join(TOOLS_DIR);
    let mcp_config = dir.join("mcp.json");
    let settings = settings(url);
    write_file(&mcp_config, &settings)?;
    if adapter == Adapter::Pi {
        write_file(&home.join(".pi/agent/mcp.json"), &pi_settings(url))?;
    }
    let skill = skill.map(|text| write_skill(&dir, text)).transpose()?;
    Ok(RunTools { mcp_config, skill })
}

/// Writes the plugin manifest and `SKILL.md` under the tools directory `dir`.
fn write_skill(dir: &Path, text: &str) -> Result<SkillFiles> {
    let skill_dir = dir.join("skills").join(SERVER_NAME);
    write_file(&dir.join(".claude-plugin/plugin.json"), &plugin_manifest())?;
    write_file(&skill_dir.join("SKILL.md"), text)?;
    Ok(SkillFiles {
        dir: skill_dir,
        plugin_dir: dir.to_path_buf(),
    })
}

/// Asks the endpoint for its tools with the token, as the agent will. Ok
/// when it answers 200 and lists `needs`. The reason is one short sentence
/// and never holds the token.
pub async fn check(
    http: &reqwest::Client,
    url: &str,
    token: &str,
    needs: &str,
) -> Result<(), String> {
    let response = http
        .post(url)
        .bearer_auth(token)
        .header("Accept", "application/json, text/event-stream")
        .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }))
        .timeout(CHECK_TIMEOUT)
        .send()
        .await
        .map_err(|error| request_failure(&error))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("the endpoint answered {}", status.as_u16()));
    }
    let body: Value = response
        .json()
        .await
        .map_err(|_| "the endpoint's answer is not JSON".to_string())?;
    let lists_it = body["result"]["tools"]
        .as_array()
        .is_some_and(|tools| tools.iter().any(|tool| tool["name"] == needs));
    if lists_it {
        Ok(())
    } else {
        Err(format!("the endpoint lists no {needs} tool"))
    }
}

/// A request that got no answer, said without the url's details.
fn request_failure(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        format!(
            "the endpoint did not answer within {} seconds",
            CHECK_TIMEOUT.as_secs()
        )
    } else if error.is_connect() {
        "connection refused".to_string()
    } else {
        "the endpoint closed the connection without an answer".to_string()
    }
}

/// Doctor's probe: makes the harness connect to `url` in a throwaway home,
/// with the token handed only through its environment. Ok holds what to
/// print after `<harness>: `.
pub fn probe(adapter: Adapter, url: &str, token: &str) -> Result<String, String> {
    let home = env::temp_dir().join(format!("hulahoop-doctor-{}", uuid::Uuid::now_v7()));
    fs::create_dir_all(&home).map_err(|error| error.to_string())?;
    let result = match adapter {
        Adapter::Pi => probe_pi(&home, url, token),
        Adapter::ClaudeCode => probe_claude(&home, url, token),
        Adapter::Fake => Err("the fake adapter has no tools".to_string()),
    };
    let _ = fs::remove_dir_all(&home);
    result
}

fn probe_pi(home: &Path, url: &str, token: &str) -> Result<String, String> {
    write_file(&home.join(".pi/agent/mcp.json"), &settings(url))
        .map_err(|error| error.to_string())?;
    let output = harness_output(home, token, "pi", &["mcp", "list", "--json"], &[])?;
    let tools = parse_pi_mcp_list(&output)?;
    Ok(format!("connected to {url}, {tools} tools"))
}

fn probe_claude(home: &Path, url: &str, token: &str) -> Result<String, String> {
    let config = home.join(".claude");
    let config = config.to_string_lossy();
    let extra = [("CLAUDE_CONFIG_DIR", config.as_ref())];
    let entry = server_entry(url).to_string();
    harness_output(
        home,
        token,
        "claude",
        &["mcp", "add-json", "-s", "user", SERVER_NAME, &entry],
        &extra,
    )?;
    let output = harness_output(home, token, "claude", &["mcp", "list"], &extra)?;
    parse_claude_mcp_list(&output)?;
    Ok(format!("connected to {url}"))
}

/// Runs one harness command with a cleared environment and returns its
/// stdout. A non-zero exit still returns stdout: Pi exits 1 when a server
/// failed, and says why in what it prints.
fn harness_output(
    home: &Path,
    token: &str,
    program: &str,
    args: &[&str],
    extra: &[(&str, &str)],
) -> Result<String, String> {
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(home)
        .env_clear()
        .env("PATH", env::var("PATH").unwrap_or_default())
        .env("HOME", home)
        .env("HULAHOOP_MCP_TOKEN", token)
        .envs(extra.iter().copied());
    let output = output_within(&mut command, PROBE_TIMEOUT)
        .map_err(|error| format!("{program} {}: {error}", args[..2].join(" ")))?;
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

/// The `hulahoop` server's tool count from `pi mcp list --json`, or why it
/// is not connected.
pub fn parse_pi_mcp_list(output: &str) -> Result<usize, String> {
    let list: Value =
        serde_json::from_str(output.trim()).map_err(|_| "pi printed no server list".to_string())?;
    let entry = list["servers"]
        .as_array()
        .and_then(|servers| servers.iter().find(|server| server["name"] == SERVER_NAME));
    let Some(entry) = entry else {
        return Err(list["errors"]
            .as_array()
            .and_then(|errors| errors.first())
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| "pi listed no hulahoop server".to_string()));
    };
    if entry["state"] == "connected" {
        return Ok(entry["tools"].as_array().map_or(0, Vec::len));
    }
    Err(entry["error"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| format!("the hulahoop server is {}", entry["state"])))
}

/// Whether `claude mcp list` says the `hulahoop` server is connected; if not,
/// the text after ` - ` on its line.
pub fn parse_claude_mcp_list(output: &str) -> Result<(), String> {
    let line = output
        .lines()
        .find(|line| line.starts_with(&format!("{SERVER_NAME}:")))
        .ok_or_else(|| "claude listed no hulahoop server".to_string())?;
    if line.contains("Connected") {
        return Ok(());
    }
    Err(line
        .split_once(" - ")
        .map_or(line, |(_, status)| status)
        .trim()
        .to_string())
}

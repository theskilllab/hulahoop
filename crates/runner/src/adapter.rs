//! Turning one adapter into one process. The runner owns process groups and
//! timeouts; the adapter layer owns nothing but argv.

use crate::resources::Meter;
use crate::sandbox::Confinement;
use crate::tools::{RunTools, SERVER_NAME};
use crate::{resources, sandbox};
use anyhow::{Context, Result};
use hulahoop_core::Adapter;
use std::path::Path;
use std::path::PathBuf;
use std::process::Child;
use std::process::{Command, Stdio};
use std::{env, fs};

/// Which pass of a turn a harness process is: the turn itself, the one more
/// try a turn gets when its harness quit on an error, or the one reminder a
/// turn gets when it ended without the tool call it owed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pass {
    First,
    Again,
    Reminder,
}

impl Pass {
    /// What the harness is told of a pass after the first, for the fake
    /// adapter's scripts.
    fn name(self) -> Option<&'static str> {
        match self {
            Pass::First => None,
            Pass::Again => Some("again"),
            Pass::Reminder => Some("reminder"),
        }
    }
}

/// The harness session a run turn keeps, so a second try and the reminder land
/// in the same conversation. The run's id is the session's.
pub struct Session<'a> {
    pub id: &'a str,
    pub home: &'a Path,
    pub pass: Pass,
}

pub struct Invocation {
    pub program: String,
    pub args: Vec<String>,
    /// Variables the process starts with, on top of the runner's own.
    pub env: Vec<(String, String)>,
}

/// Build the argv for one role run.
///
/// `pi` and `claude` both take the prompt as the trailing message and the role
/// instructions as a system prompt, so the same two files serve both: the
/// prompt text is the role, the message is the task.
///
/// The instructions go in by file, never as an argument. Anything in argv is in
/// every process listing, and an agent cleaning up with `pkill -f "run tests"`
/// matched its own instructions (which name `run tests`) and killed itself.
///
/// `tools` are Hulahoop's MCP settings and skill for this run; without them
/// (a job, or the fake adapter) the argv is the harness's bare one.
///
/// `session` pins a run turn's harness session; without it (a job, Lumi) the
/// harness keeps none.
#[expect(
    clippy::too_many_lines,
    reason = "longer than the limit when it was set; split it"
)]
pub fn invocation(
    adapter: Adapter,
    model: &str,
    system_prompt_file: &Path,
    message: &str,
    tools: Option<&RunTools>,
    session: Option<&Session>,
) -> Result<Invocation> {
    let system_prompt_file = system_prompt_file.to_string_lossy().to_string();
    let mut env: Vec<(String, String)> = Vec::new();
    if let Some(pass) = session.and_then(|session| session.pass.name()) {
        env.push(("HULAHOOP_TURN_PASS".to_string(), pass.to_string()));
    }
    let (program, args) = match adapter {
        Adapter::Pi => {
            // An empty model means "whatever the adapter is configured for", so the
            // flag is left out rather than passed empty.
            let mut args: Vec<String> =
                vec!["-p".to_string(), "--mode".to_string(), "json".to_string()];
            match session {
                // Both passes name the session: Pi uses it when it exists
                // and makes it otherwise.
                Some(session) => {
                    args.push("--session-id".to_string());
                    args.push(session.id.to_string());
                    args.push("--session-dir".to_string());
                    args.push(
                        session
                            .home
                            .join(".pi/agent/sessions")
                            .to_string_lossy()
                            .to_string(),
                    );
                }
                None => args.push("--no-session".to_string()),
            }
            // A run sees what Hulahoop hands it and nothing of the user's
            // own setup: no extensions or packages, no prompt templates or
            // themes, and no context files Pi would collect from the
            // directories above the checkout. The checkout's own
            // instructions come in through `repo_instructions`.
            args.extend(
                [
                    "--no-extensions",
                    "--no-context-files",
                    "--no-prompt-templates",
                    "--no-themes",
                ]
                .map(str::to_string),
            );
            if let Some(tools) = tools {
                // `--no-extensions` turns off Pi's built-in MCP too, so it is
                // loaded by name; it reads its servers from the run home's
                // `.pi/agent/mcp.json`, as Pi has no flag naming the file.
                args.push("-e".to_string());
                args.push("builtin:mcp".to_string());
                args.extend(tools.skill_args("--skill", |skill| &skill.dir));
            }
            if !model.trim().is_empty() {
                args.push("--model".to_string());
                args.push(model.to_string());
            }
            args.push("--approve".to_string());
            // `--system-prompt` reads an existing file's contents.
            args.push("--system-prompt".to_string());
            args.push(system_prompt_file);
            args.push(message.to_string());
            ("pi".to_string(), args)
        }
        Adapter::ClaudeCode => {
            let mut args: Vec<String> = vec![
                "-p".to_string(),
                "--output-format".to_string(),
                "stream-json".to_string(),
                "--verbose".to_string(),
            ];
            if !model.trim().is_empty() {
                args.push("--model".to_string());
                args.push(model.to_string());
            }
            // Only the checkout's settings apply, and no MCP server but
            // Hulahoop's is started: the user's settings, hooks and servers
            // stay on the host.
            match session.map(|session| (session.pass, session.id)) {
                Some((Pass::First, id)) => {
                    args.push("--session-id".to_string());
                    args.push(id.to_string());
                }
                Some((Pass::Again | Pass::Reminder, id)) => {
                    args.push("--resume".to_string());
                    args.push(id.to_string());
                }
                None => {}
            }
            args.push("--setting-sources".to_string());
            args.push("project,local".to_string());
            args.push("--strict-mcp-config".to_string());
            if let Some(tools) = tools {
                args.push("--mcp-config".to_string());
                args.push(tools.mcp_config.to_string_lossy().to_string());
                // Claude Code has no `--skill`; the skill comes as a plugin.
                args.extend(tools.skill_args("--plugin-dir", |skill| &skill.plugin_dir));
                // Nobody is there to answer a prompt. Variadic, so `=`.
                args.push(format!("--allowedTools=mcp__{SERVER_NAME}"));
            }
            args.push("--append-system-prompt-file".to_string());
            args.push(system_prompt_file);
            // The environment is the boundary in v0: the agent cannot see the user's
            // shell or credentials, so its permission prompts would deadlock a
            // non-interactive run.
            args.push("--permission-mode".to_string());
            args.push("bypassPermissions".to_string());
            args.push("--dangerously-skip-permissions".to_string());
            // A turn ends when its work ends. A monitor or background task
            // wakes the agent after it has handed over, and its stray reply
            // would stand in for the handover. The tool names were checked
            // against Claude Code 2.1.332. The option is variadic, so it takes
            // its value after `=`: a separate value would swallow the prompt.
            args.push("--disallowedTools=Monitor,CronCreate,ScheduleWakeup".to_string());
            env.push((
                "CLAUDE_CODE_DISABLE_BACKGROUND_TASKS".to_string(),
                "1".to_string(),
            ));
            // With no background tasks, builds and test suites run in the
            // foreground. Claude Code cuts a shell call at 2 minutes by default
            // and 10 at most; size both against the 120 minute turn limit.
            env.push((
                "BASH_DEFAULT_TIMEOUT_MS".to_string(),
                (15 * 60 * 1000).to_string(),
            ));
            env.push((
                "BASH_MAX_TIMEOUT_MS".to_string(),
                (90 * 60 * 1000).to_string(),
            ));
            // ask_for_build_room holds the call for up to 240 s while the run
            // waits for build room; the tool call must outlast it.
            env.push(("MCP_TOOL_TIMEOUT".to_string(), (300 * 1000).to_string()));
            args.push(message.to_string());
            ("claude".to_string(), args)
        }
        // The fake adapter is a script: the fixture and the end-to-end test own
        // the behavior, so the product code stays free of test scenarios.
        Adapter::Fake => {
            let script =
                env::var("HULAHOOP_FAKE_SCRIPT").unwrap_or_else(|_| "fake-agent.sh".to_string());
            (
                script,
                vec![
                    "--model".to_string(),
                    model.to_string(),
                    "--message".to_string(),
                    message.to_string(),
                ],
            )
        }
    };
    Ok(Invocation { program, args, env })
}

/// What a turn is told when it ended without the tool call it owed:
/// `record_verdict` (or `ask_question`) when it recorded no result, and
/// `name_commit` when it changed files and named no commit.
pub fn reminder_message(owes_result: bool, owes_title: bool) -> String {
    let mut message = String::new();
    if owes_result {
        message.push_str(
            "Your turn ended without the tool call that ends it. Nothing is read from your \
             closing message. Call `record_verdict` now, or `ask_question` if a person has to \
             decide something first.",
        );
    } else if owes_title {
        message.push_str("Your turn changed files but did not name its commit.");
    }
    if owes_title {
        message.push_str(" Call `name_commit` with the commit's title.");
    }
    message.push_str(
        " Make only these calls: do no other work and do not repeat your closing message.",
    );
    message
}

/// What a turn is told when its harness quit on an error and it is started
/// once more in the same session.
pub fn cut_off_message() -> String {
    "Your turn was cut off: the harness stopped on an error before the turn ended. What you \
     did so far is still in place. Check where you were, carry on from there, and end the \
     turn with the tool call that ends it."
        .to_string()
}

/// The message the agent receives. Everything it must know is in `input.json`
/// and in the instructions it was started with, so the message only says where to
/// look and how to end the turn.
///
/// The opening message for a run on a task with no repository: the directory is
/// scratch space, and the result is the closing message.
pub fn scratch_message_for(agent_name: &str, input_path: &Path, scratch: &Path) -> String {
    let who = if agent_name.trim().is_empty() {
        "one task"
    } else {
        agent_name.trim()
    };
    format!(
        "You are {who} for one task.\n\nRead {} first; it carries the task, its files, the latest comments, the parent turn, and the limits.\nThis task has no repository. Work in the empty scratch directory at {}; it is deleted when the turn ends, so put your result in your final message.\n\nWhen you are done, end the turn through Hulahoop's tools, as your instructions say.",
        input_path.display(),
        scratch.display(),
    )
}

pub fn message_for(agent_name: &str, input_path: &Path, checkout: &Path) -> String {
    let who = if agent_name.trim().is_empty() {
        "one task"
    } else {
        agent_name.trim()
    };
    format!(
        "You are {who} for one task.\n\nRead {} first; it carries the task, its files, the latest comments, the parent turn, and the limits.\nWork in the checkout at {}.\n\nWhen you are done, end the turn through Hulahoop's tools, as your instructions say.",
        input_path.display(),
        checkout.display(),
    )
}

/// The checkout's own agent instructions, for a harness that no longer finds
/// them itself. Pi runs with `--no-context-files`, which keeps out the
/// `AGENTS.md` files of every directory above the checkout, so the checkout's
/// `AGENTS.md` (or `CLAUDE.md` when it has none) is added to its instructions.
/// Claude Code still reads the checkout's `CLAUDE.md` itself.
pub fn repo_instructions(adapter: Adapter, checkout: &Path) -> String {
    if adapter != Adapter::Pi {
        return String::new();
    }
    for name in ["AGENTS.md", "CLAUDE.md"] {
        let path = checkout.join(name);
        // A link could point outside the checkout; only a plain file counts.
        let plain = fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file());
        if !plain {
            continue;
        }
        if let Ok(text) = fs::read_to_string(&path) {
            if !text.trim().is_empty() {
                return format!(
                    "\n\n# The repository's instructions ({name})\n\n{}\n",
                    text.trim()
                );
            }
        }
    }
    String::new()
}

/// Write the instructions where the agent's command line can point at them:
/// the run's artifact directory, outside the checkout, so nothing commits it.
pub fn write_system_prompt(dir: &Path, text: &str) -> Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let path = dir.join("system-prompt.md");
    fs::write(&path, text).with_context(|| format!("writing {}", path.display()))?;
    Ok(fs::canonicalize(&path).unwrap_or(path))
}

/// Spawn the agent in its own process group so a cancel or a timeout can kill
/// the whole tree, including a build the agent started. With a `sandbox` the
/// command runs inside it, in a session of its own: the process group is still
/// the agent's pid, and the runner's terminal is out of its reach. With a
/// run's `meter` the agent starts inside the run's control group, so all it
/// starts is the run's.
pub fn spawn(
    invocation: &Invocation,
    cwd: &Path,
    env: &[(String, String)],
    sandbox: Option<&Confinement>,
    meter: Option<&Meter>,
) -> Result<Child> {
    let mut argv = vec![invocation.program.clone()];
    argv.extend(invocation.args.iter().cloned());
    if let Some(sandbox) = sandbox {
        argv = sandbox.wrap(cwd, &argv)?;
    }
    let mut command = Command::new(&argv[0]);
    command
        .args(&argv[1..])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env_clear();
    for (key, value) in env.iter().chain(&invocation.env) {
        command.env(key, value);
    }
    #[cfg(unix)]
    match sandbox {
        Some(_) => sandbox::own_session(&mut command),
        None => {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
    }
    if let Some(meter) = meter {
        meter.enter_group(&mut command);
    }
    let child = command
        .spawn()
        .with_context(|| format!("starting {}", invocation.program))?;
    // An agent and what it builds give way before the runner and the server.
    resources::prefer_as_oom_victim(child.id());
    Ok(child)
}

#[cfg(test)]
mod tests;

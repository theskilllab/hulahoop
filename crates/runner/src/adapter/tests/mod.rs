use super::*;
use std::os::unix::fs::symlink;
use std::{env, fs};

/// The instructions reach the agent as a file: no argument carries their
/// text, so a `pkill -f` pattern taken from them cannot match the agent.
#[test]
fn instructions_stay_out_of_argv() {
    let dir = env::temp_dir().join(format!("hulahoop-argv-{}", uuid::Uuid::now_v7()));
    let instructions = "Run `make check` before you hand over.";
    let file = write_system_prompt(&dir, instructions).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), instructions);
    for (adapter, flag) in [
        (Adapter::Pi, "--system-prompt"),
        (Adapter::ClaudeCode, "--append-system-prompt-file"),
    ] {
        let invocation =
            invocation(adapter, "model-x", &file, "Read input.json", None, None).unwrap();
        assert!(invocation
            .args
            .iter()
            .all(|arg| !arg.contains("make check")));
        let at = invocation.args.iter().position(|arg| arg == flag).unwrap();
        assert_eq!(invocation.args[at + 1], file.to_string_lossy());
    }
    let _ = fs::remove_dir_all(dir);
}

/// A harness loads nothing of the user's own setup: Pi starts without
/// extensions, context files, prompt templates or themes, and Claude Code
/// without the user's settings or MCP servers.
#[test]
fn a_harness_starts_without_the_users_setup() {
    let file = Path::new("/tmp/system-prompt.md");
    let pi = invocation(Adapter::Pi, "anthropic/x", file, "go", None, None).unwrap();
    for flag in [
        "--no-extensions",
        "--no-context-files",
        "--no-prompt-templates",
        "--no-themes",
    ] {
        assert!(pi.args.iter().any(|arg| arg == flag), "pi lacks {flag}");
    }
    let claude = invocation(Adapter::ClaudeCode, "sonnet", file, "go", None, None).unwrap();
    let at = claude
        .args
        .iter()
        .position(|arg| arg == "--setting-sources")
        .unwrap();
    assert_eq!(claude.args[at + 1], "project,local");
    assert!(claude.args.iter().any(|arg| arg == "--strict-mcp-config"));
}

/// Pi no longer collects context files itself, so the checkout's own
/// `AGENTS.md` is handed to it; a linked one is not followed.
#[test]
fn the_checkouts_instructions_reach_pi() {
    let dir = env::temp_dir().join(format!("hulahoop-agents-{}", uuid::Uuid::now_v7()));
    fs::create_dir_all(&dir).unwrap();
    assert_eq!(repo_instructions(Adapter::Pi, &dir), "");
    fs::write(dir.join("CLAUDE.md"), "Claude notes").unwrap();
    assert!(repo_instructions(Adapter::Pi, &dir).contains("Claude notes"));
    fs::write(dir.join("AGENTS.md"), "Use make check.").unwrap();
    let added = repo_instructions(Adapter::Pi, &dir);
    assert!(added.contains("(AGENTS.md)") && added.contains("Use make check."));
    assert_eq!(repo_instructions(Adapter::ClaudeCode, &dir), "");
    #[cfg(unix)]
    {
        let outside = dir.join("outside.md");
        fs::write(&outside, "secret").unwrap();
        fs::remove_file(dir.join("AGENTS.md")).unwrap();
        fs::remove_file(dir.join("CLAUDE.md")).unwrap();
        symlink(&outside, dir.join("AGENTS.md")).unwrap();
        assert_eq!(repo_instructions(Adapter::Pi, &dir), "");
    }
    let _ = fs::remove_dir_all(dir);
}

/// A Claude Code turn ends when its work ends: no background task or
/// monitor can wake the agent after it has handed over.
#[test]
fn claude_cannot_start_background_tasks() {
    let file = Path::new("/tmp/system-prompt.md");
    let claude = invocation(Adapter::ClaudeCode, "sonnet", file, "go", None, None).unwrap();
    let denied = claude
        .args
        .iter()
        .find_map(|arg| arg.strip_prefix("--disallowedTools="))
        .expect("--disallowedTools is set with an attached value");
    assert!(denied.contains("Monitor"));
    // The option is variadic: the prompt must stay the last argument.
    assert_eq!(claude.args.last().map(String::as_str), Some("go"));
    assert!(claude
        .env
        .iter()
        .any(|(k, v)| k == "CLAUDE_CODE_DISABLE_BACKGROUND_TASKS" && v == "1"));
    let env_value = |key: &str| {
        claude
            .env
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    };
    assert_eq!(env_value("BASH_DEFAULT_TIMEOUT_MS"), Some("900000"));
    assert_eq!(env_value("BASH_MAX_TIMEOUT_MS"), Some("5400000"));
    // ask_for_build_room holds for up to 240 s: the tool call outlasts it.
    assert_eq!(env_value("MCP_TOOL_TIMEOUT"), Some("300000"));
    let pi = invocation(Adapter::Pi, "m", file, "go", None, None).unwrap();
    assert!(pi.env.is_empty());
}

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    let at = args.iter().position(|arg| arg == name)?;
    args.get(at + 1).map(String::as_str)
}

/// A run turn pins its harness session to the run's id: Claude Code
/// starts it, then resumes it for the reminder; Pi names the same
/// session and directory on both passes. Only the reminder pass says so
/// in its environment.
#[test]
fn a_run_turn_keeps_one_session_across_its_passes() {
    let file = Path::new("/tmp/system-prompt.md");
    let home = Path::new("/tmp/run-home");
    let session = |pass| Session {
        id: "run-1",
        home,
        pass,
    };
    let pass_env = |invocation: &Invocation| {
        invocation
            .env
            .iter()
            .find(|(key, _)| key == "HULAHOOP_TURN_PASS")
            .map(|(_, value)| value.clone())
    };
    let first = session(Pass::First);
    let reminder = session(Pass::Reminder);
    let claude = |s| invocation(Adapter::ClaudeCode, "m", file, "go", None, Some(s)).unwrap();
    let (one, two) = (claude(&first), claude(&reminder));
    assert_eq!(flag(&one.args, "--session-id"), Some("run-1"));
    assert_eq!(flag(&one.args, "--resume"), None);
    assert_eq!(flag(&two.args, "--resume"), Some("run-1"));
    assert_eq!(flag(&two.args, "--session-id"), None);
    assert_eq!(two.args.last().map(String::as_str), Some("go"));
    assert_eq!(pass_env(&one), None);
    assert_eq!(pass_env(&two).as_deref(), Some("reminder"));

    let pi = |s| invocation(Adapter::Pi, "m", file, "go", None, Some(s)).unwrap();
    for args in [pi(&first).args, pi(&reminder).args] {
        assert!(!args.iter().any(|arg| arg == "--no-session"), "{args:?}");
        assert_eq!(flag(&args, "--session-id"), Some("run-1"));
        assert_eq!(
            flag(&args, "--session-dir"),
            Some("/tmp/run-home/.pi/agent/sessions")
        );
    }
    assert_eq!(pass_env(&pi(&reminder)).as_deref(), Some("reminder"));

    let fake = invocation(Adapter::Fake, "m", file, "go", None, Some(&reminder)).unwrap();
    assert_eq!(pass_env(&fake).as_deref(), Some("reminder"));
}

/// Jobs and Lumi keep no session: the argv is as it always was.
#[test]
fn without_a_session_the_argv_is_unchanged() {
    let file = Path::new("/tmp/system-prompt.md");
    let pi = invocation(Adapter::Pi, "m", file, "go", None, None).unwrap();
    assert!(pi.args.iter().any(|arg| arg == "--no-session"));
    assert_eq!(flag(&pi.args, "--session-id"), None);
    let claude = invocation(Adapter::ClaudeCode, "m", file, "go", None, None).unwrap();
    assert_eq!(flag(&claude.args, "--session-id"), None);
    assert_eq!(flag(&claude.args, "--resume"), None);
    assert!(claude
        .env
        .iter()
        .all(|(key, _)| key != "HULAHOOP_TURN_PASS"));
}

/// The reminder names the calls owed, and nothing else.
#[test]
fn the_reminder_names_only_the_calls_owed() {
    let result = reminder_message(true, false);
    assert!(result.contains("`record_verdict`") && result.contains("`ask_question`"));
    assert!(!result.contains("name_commit"));
    let title = reminder_message(false, true);
    assert!(title.starts_with("Your turn changed files but did not name its commit."));
    assert!(title.contains("`name_commit`") && !title.contains("record_verdict"));
    let both = reminder_message(true, true);
    assert!(both.contains("record_verdict") && both.contains("name_commit"));
    for message in [result, title, both] {
        assert!(message.ends_with("do not repeat your closing message."));
        assert!(!message.to_lowercase().contains("marker"), "{message}");
        assert!(!message.contains("HULAHOOP_"), "{message}");
    }
}

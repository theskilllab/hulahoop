//! Acceptance tests for `hulahoop doctor`'s `tools` lines: whether a run of
//! each harness can reach Hulahoop's MCP tools.
//!
//! The binary is run for real with stand-ins for every program it probes, on
//! a PATH of their own, so the result does not depend on what this machine
//! has installed. The stand-ins log their argv and the token they were given.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

const TOKEN: &str = "server-token-for-doctor-tests";

fn temp_dir(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "hulahoop-doctor-tools-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn executable(path: &Path, text: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Stand-ins for the six programs doctor probes. `pi` and `claude` answer
/// `mcp list` as Pi 1.5.2 and Claude Code 2.1.322 do; every call is logged
/// to `log` with its argv and `$HULAHOOP_MCP_TOKEN`.
fn stand_ins(bin: &Path, log: &Path) {
    std::fs::create_dir_all(bin).unwrap();
    for name in ["nix", "direnv", "just", "jj"] {
        executable(&bin.join(name), &format!("#!/bin/sh\necho '{name} 1.0'\n"));
    }
    let log = log.display();
    executable(
        &bin.join("pi"),
        &format!(
            r#"#!/bin/sh
echo "pi argv: $* token: $HULAHOOP_MCP_TOKEN" >> '{log}'
case "$1" in
  --version) echo '1.5.2' ;;
  mcp)
    cat "$HOME/.pi/agent/mcp.json" > '{log}.pi-mcp.json'
    cat <<'EOF'
{{"servers":[{{"name":"hulahoop","state":"connected","exposure":"direct","tools":[{{"name":"read_task"}},{{"name":"record_verdict"}},{{"name":"ask_question"}}]}}],"errors":[]}}
EOF
    ;;
esac
"#
        ),
    );
    executable(
        &bin.join("claude"),
        &format!(
            r#"#!/bin/sh
echo "claude argv: $* token: $HULAHOOP_MCP_TOKEN" >> '{log}'
case "$1 $2" in
  "--version "*) echo '2.1.322 (Claude Code)' ;;
  "mcp add-json") echo 'Added http MCP server hulahoop to user config' ;;
  "mcp list")
    printf 'Checking MCP server health…\n\nhulahoop: http://127.0.0.1:9/mcp (HTTP) - ✘ Failed to connect — ECONNREFUSED: Unable to connect.\n'
    ;;
esac
"#
        ),
    );
}

fn doctor(data: &Path, bin: &Path) -> Output {
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    Command::new(env!("CARGO_BIN_EXE_hulahoop"))
        .arg("doctor")
        .env("HULAHOOP_DATA", data)
        .env("PATH", path)
        .output()
        .expect("run hulahoop doctor")
}

fn text(output: &Output) -> String {
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn tools_lines(out: &str) -> Vec<&str> {
    out.lines()
        .filter(|line| line.get(6..15) == Some("tools    "))
        .collect()
}

/// With no server on the data directory there is nothing to connect to: one
/// `skip` line, and it is not a failure.
#[test]
fn without_a_server_doctor_skips_the_tools_and_does_not_fail() {
    let root = temp_dir("skip");
    let data = root.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let (bin, log) = (root.join("bin"), root.join("calls.log"));
    stand_ins(&bin, &log);

    let output = doctor(&data, &bin);
    let out = text(&output);
    let lines = tools_lines(&out);
    assert_eq!(lines.len(), 1, "one tools line:\n{out}");
    assert!(lines[0].starts_with("skip  tools    "), "{out}");
    assert!(lines[0].contains(&data.display().to_string()), "{out}");
    assert!(lines[0].contains("hulahoop up"), "{out}");
    assert!(output.status.success(), "a skip is not a failure:\n{out}");
    let calls = std::fs::read_to_string(&log).unwrap_or_default();
    assert!(
        !calls.contains("mcp"),
        "no harness was asked to connect:\n{calls}"
    );
    let _ = std::fs::remove_dir_all(root);
}

/// With a server running, each harness is made to connect to its endpoint
/// and gets a line of its own; the token travels by environment only.
#[test]
fn with_a_server_doctor_says_per_harness_whether_the_tools_are_reached() {
    let root = temp_dir("live");
    let data = root.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let (bin, log) = (root.join("bin"), root.join("calls.log"));
    stand_ins(&bin, &log);
    // A live server, as `already_running` sees one: this test's own pid.
    let url = "http://127.0.0.1:4999";
    std::fs::write(
        data.join("connection.json"),
        serde_json::json!({
            "url": url,
            "port": 4999,
            "token": TOKEN,
            "pid": std::process::id(),
        })
        .to_string(),
    )
    .unwrap();

    let output = doctor(&data, &bin);
    let out = text(&output);
    let lines = tools_lines(&out);
    assert_eq!(lines.len(), 2, "one tools line per harness:\n{out}");
    assert!(
        lines.contains(&format!("ok    tools    pi: connected to {url}/mcp, 3 tools").as_str()),
        "{out}"
    );
    let claude = lines
        .iter()
        .find(|line| line.starts_with("fail  tools    claude: "))
        .unwrap_or_else(|| panic!("no failing claude line:\n{out}"));
    assert!(claude.contains("Failed to connect"), "{claude}");
    assert!(
        !output.status.success(),
        "a harness that cannot connect fails doctor"
    );

    let calls = std::fs::read_to_string(&log).unwrap();
    let mcp_calls: Vec<&str> = calls
        .lines()
        .filter(|line| line.contains(" mcp "))
        .collect();
    assert!(
        mcp_calls
            .iter()
            .any(|line| line.starts_with("pi argv: mcp list --json")),
        "{calls}"
    );
    assert!(
        mcp_calls
            .iter()
            .any(|line| line.starts_with("claude argv: mcp add-json -s user hulahoop")),
        "{calls}"
    );
    assert!(
        mcp_calls
            .iter()
            .any(|line| line.starts_with("claude argv: mcp list")),
        "{calls}"
    );
    for line in &mcp_calls {
        let (argv, token) = line.split_once(" token: ").unwrap();
        assert!(!argv.contains(TOKEN), "the token is in argv: {line}");
        assert_eq!(token, TOKEN, "the token is handed by environment: {line}");
    }
    // Pi read the same settings a run gets, with no token in them.
    let settings = std::fs::read_to_string(format!("{}.pi-mcp.json", log.display())).unwrap();
    assert!(!settings.contains(TOKEN), "{settings}");
    let settings: serde_json::Value = serde_json::from_str(&settings).unwrap();
    assert_eq!(
        settings["mcpServers"]["hulahoop"]["url"],
        format!("{url}/mcp")
    );
    let _ = std::fs::remove_dir_all(root);
}

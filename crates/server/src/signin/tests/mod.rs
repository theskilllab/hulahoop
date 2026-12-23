use super::*;
use crate::connectors;
use crate::db::Db;
use std::env;
use std::fs;
use std::fs::Permissions;
use tokio::time;
use tokio::time::Instant;

#[test]
fn pi_output_yields_the_link_the_code_and_the_prompt() {
    let mut output = Output::default();
    let parsed = output.push(
            b"\x1b[1mSelect Anthropic login method:\x1b[0m Copy code login (headless)\r\nOpen this URL to sign in:\r\n  https://claude.ai/oauth/authorize?code=true&state=abc\r\nPaste the code Anthropic shows after you sign in: (code#state): ",
        );
    assert_eq!(
        parsed.url.as_deref(),
        Some("https://claude.ai/oauth/authorize?code=true&state=abc")
    );
    assert!(parsed.needs_code);
    assert!(parsed.user_code.is_none());

    let mut output = Output::default();
    let parsed = output.push(
            b"Select OpenAI Codex login method: Device code login (headless)\nOpen https://auth.openai.com/codex/device and enter code: 1MRK-O9PDA\nWaiting for authentication...\n",
        );
    assert_eq!(
        parsed.url.as_deref(),
        Some("https://auth.openai.com/codex/device")
    );
    assert_eq!(parsed.user_code.as_deref(), Some("1MRK-O9PDA"));
    assert!(!parsed.needs_code);
}

/// A read can end anywhere: inside the link, the device code, a character
/// or an escape sequence. Nothing is taken until it is whole.
#[test]
fn a_link_or_code_cut_across_reads_is_taken_whole() {
    let mut output = Output::default();
    let parsed = output.push(b"Open this URL to sign in:\r\n  https://claude.ai/oauth/auth");
    assert!(parsed.url.is_none(), "half a link is not a link");
    let parsed = output.push(b"orize?code=true&state=abc\r\nPaste the code");
    assert_eq!(
        parsed.url.as_deref(),
        Some("https://claude.ai/oauth/authorize?code=true&state=abc")
    );
    assert!(parsed.needs_code);

    let mut output = Output::default();
    let parsed = output.push(b"Open https://auth.openai.com/codex/device and enter code: 1MRK");
    assert!(parsed.user_code.is_none());
    let parsed = output.push(b"-O9PDA\nWaiting");
    assert_eq!(parsed.user_code.as_deref(), Some("1MRK-O9PDA"));

    // A character and a colour code split between reads.
    let mut output = Output::default();
    let text = "S\u{e9}lect \u{1b}[1mlogin\u{1b}[0m done\n".as_bytes();
    let split = text.iter().position(|byte| *byte == 0xc3).unwrap() + 1;
    output.push(&text[..split]);
    let escape = text.iter().position(|byte| *byte == 0x1b).unwrap() + 2;
    output.push(&text[split..escape]);
    output.push(&text[escape..]);
    assert_eq!(output.text, "S\u{e9}lect login done\n");
}

/// Only the newest output is kept, so a prompt after a long spinner is
/// still seen, and the code mark moves with the text.
#[test]
fn the_output_keeps_its_tail() {
    let mut output = Output::default();
    output.push(b"Paste the code: ");
    output.submitted("first");
    let spinner = vec![b'.'; OUTPUT_LIMIT + 10];
    assert!(!output.push(&spinner).needs_code);
    assert!(output.text.len() <= OUTPUT_LIMIT);
    let parsed = output.push(b"\nInvalid code. Paste the code again: ");
    assert!(parsed.needs_code, "a prompt after the code is seen");
    assert!(output.failure().starts_with("Invalid code."));
}

#[test]
fn a_failure_message_leaves_out_tokens_and_pasted_codes() {
    let mut output = Output::default();
    output.push(b"Paste the code: ");
    output.submitted("secret-code#state");
    output.push(b"secret-code#state\nError: invalid_grant\nrefresh token: abc\n");
    assert_eq!(output.failure(), "Error: invalid_grant");
}

/// A login Pi writes for the provider, as its fake does.
const WRITE_LOGIN: &str = r#"mkdir -p "$HOME/.pi/agent"
printf '{"%s":{"type":"oauth","access":"a-%s","refresh":"r","expires":4102444800000,"email":"me@example.com"}}' "$3" "$code" > "$HOME/.pi/agent/auth.json"
"#;

/// An engine on a fresh database whose Pi is the given script.
async fn engine_with_pi(name: &str, script: &str, timeout: Duration) -> (Arc<Engine>, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let directory = env::temp_dir().join(format!("hulahoop-signin-{name}-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    db.seed_local().await.unwrap();
    let pi = directory.join("fake-pi");
    fs::write(&pi, format!("#!/bin/sh\n{script}")).unwrap();
    fs::set_permissions(&pi, Permissions::from_mode(0o755)).unwrap();
    let mut engine = Engine::new(db);
    engine.pi_bin = pi;
    engine.signins.timeout = timeout;
    (Arc::new(engine), directory)
}

async fn wait_until_finished(engine: &Engine, id: &ID) -> SignIn {
    for _ in 0..100 {
        let view = status(engine, id).unwrap().unwrap();
        if view.is_finished() {
            return view;
        }
        time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the sign-in did not finish");
}

fn scratch_homes_left(directory: &Path) -> usize {
    fs::read_dir(directory.join("signin"))
        .map(|entries| entries.count())
        .unwrap_or(0)
}

#[tokio::test]
async fn a_pasted_code_completes_a_claude_sign_in() {
    let script = format!(
        r#"[ "$1 $2 $3 $4" = "auth login anthropic --no-browser" ] || exit 9
[ -e "$HOME/.pi/agent/auth.json" ] && exit 8
echo "Open this URL to sign in:"
echo "  https://claude.ai/oauth/authorize?code=true&state=abc"
printf "Paste the code Anthropic shows after you sign in: "
read code
{WRITE_LOGIN}"#
    );
    let (engine, directory) = engine_with_pi("claude", &script, SIGN_IN_TIMEOUT).await;
    let started = start(&engine, "claude-sub").await.unwrap();
    assert_eq!(started.state, "waiting");
    assert_eq!(
        started.url.as_deref(),
        Some("https://claude.ai/oauth/authorize?code=true&state=abc")
    );
    // `start` answers once the link shows; the prompt can reach the pty a
    // moment later (macOS), so wait for it the way the screen polls.
    let deadline = Instant::now() + Duration::from_secs(10);
    while !status(&engine, &started.id).unwrap().unwrap().needs_code {
        assert!(Instant::now() < deadline, "the prompt never came");
        time::sleep(Duration::from_millis(20)).await;
    }

    let answered = submit_code(&engine, &started.id, "the-code#abc")
        .await
        .unwrap();
    assert_eq!(answered.state, "done", "{:?}", answered.error);
    let connection = engine
        .connections()
        .await
        .unwrap()
        .into_iter()
        .find(|connection| connection.id == "claude-sub")
        .unwrap();
    assert!(connection.connected);
    assert_eq!(connection.label.as_deref(), Some("me@example.com"));
    let entry = connectors::entry("claude-sub").unwrap();
    let oauth = engine.secrets(entry).await.unwrap().unwrap().oauth.unwrap();
    assert!(oauth.contains("a-the-code#abc"));
    assert_eq!(scratch_homes_left(&directory), 0);
    let _ = fs::remove_dir_all(directory);
}

#[tokio::test]
async fn a_device_code_sign_in_shows_the_code_and_finishes_alone() {
    let script = format!(
        r#"echo "Open https://auth.openai.com/codex/device and enter code: 1MRK-O9PDA"
echo "Waiting for authentication..."
sleep 1
code=device
{WRITE_LOGIN}"#
    );
    let (engine, directory) = engine_with_pi("codex", &script, SIGN_IN_TIMEOUT).await;
    let started = start(&engine, "codex-sub").await.unwrap();
    assert_eq!(started.user_code.as_deref(), Some("1MRK-O9PDA"));
    assert_eq!(
        started.url.as_deref(),
        Some("https://auth.openai.com/codex/device")
    );
    assert!(!started.needs_code);

    let finished = wait_until_finished(&engine, &started.id).await;
    assert_eq!(finished.state, "done", "{:?}", finished.error);
    let entry = connectors::entry("codex-sub").unwrap();
    let oauth = engine.secrets(entry).await.unwrap().unwrap().oauth.unwrap();
    assert!(oauth.contains("a-device"));
    let _ = fs::remove_dir_all(directory);
}

#[tokio::test]
async fn a_failed_sign_in_reports_pi_and_stores_nothing() {
    let script = "echo 'Open https://auth.openai.com/codex/device and enter code: AB-CD'\necho 'Error: device code expired'\nexit 1\n";
    let (engine, directory) = engine_with_pi("failed", script, SIGN_IN_TIMEOUT).await;
    let started = start(&engine, "codex-sub").await.unwrap();
    let finished = wait_until_finished(&engine, &started.id).await;
    assert_eq!(finished.state, "failed");
    assert_eq!(
        finished.error.as_deref(),
        Some("Error: device code expired")
    );
    let entry = connectors::entry("codex-sub").unwrap();
    assert!(engine.secrets(entry).await.unwrap().is_none());
    assert_eq!(scratch_homes_left(&directory), 0);
    let _ = fs::remove_dir_all(directory);
}

#[tokio::test]
async fn a_sign_in_can_be_cancelled_or_time_out() {
    let script =
        "echo 'Open https://auth.openai.com/codex/device and enter code: AB-CD'\nsleep 30\n";
    let (engine, directory) = engine_with_pi("cancel", script, SIGN_IN_TIMEOUT).await;
    let started = start(&engine, "codex-sub").await.unwrap();
    assert!(cancel(&engine, &started.id).unwrap());
    assert_eq!(
        wait_until_finished(&engine, &started.id).await.state,
        "cancelled"
    );
    assert!(!cancel(&engine, &started.id).unwrap());
    assert!(submit_code(&engine, &started.id, "late").await.is_err());
    let _ = fs::remove_dir_all(directory);

    let (engine, directory) = engine_with_pi("timeout", script, Duration::from_millis(300)).await;
    let started = start(&engine, "codex-sub").await.unwrap();
    let finished = wait_until_finished(&engine, &started.id).await;
    assert_eq!(finished.state, "failed");
    assert_eq!(finished.error.as_deref(), Some("Sign-in timed out"));
    assert_eq!(scratch_homes_left(&directory), 0);
    let _ = fs::remove_dir_all(directory);
}

/// Two starts for one connector leave one live sign-in: the older one is
/// cancelled, and its login is never stored even when Pi finishes it.
#[tokio::test]
async fn a_newer_sign_in_replaces_the_older_one() {
    let script = format!(
        r#"echo "Open https://auth.openai.com/codex/device and enter code: AB-CD"
sleep 1
code=$$
{WRITE_LOGIN}"#
    );
    let (engine, directory) = engine_with_pi("replace", &script, SIGN_IN_TIMEOUT).await;
    let (first, second) = tokio::join!(start(&engine, "codex-sub"), start(&engine, "codex-sub"));
    let (first, second) = (first.unwrap(), second.unwrap());
    let first = wait_until_finished(&engine, &first.id).await;
    let second = wait_until_finished(&engine, &second.id).await;
    let states = [first.state.as_str(), second.state.as_str()];
    assert!(
        states == ["cancelled", "done"] || states == ["done", "cancelled"],
        "{states:?}"
    );
    assert_eq!(scratch_homes_left(&directory), 0);
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn leftover_homes_are_swept_and_new_ones_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let directory = env::temp_dir().join(format!("hulahoop-sweep-{}", Uuid::now_v7()));
    let home = scratch_home(&directory, Uuid::now_v7()).unwrap();
    let refresh = private_home(&directory, "refresh").unwrap();
    for dir in [directory.join("signin"), home.clone(), refresh] {
        let mode = fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "{}", dir.display());
    }
    fs::create_dir_all(home.join(".pi/agent")).unwrap();
    fs::write(home.join(".pi/agent/auth.json"), "{}").unwrap();
    sweep(&directory);
    assert_eq!(scratch_homes_left(&directory), 0);
    let _ = fs::remove_dir_all(directory);
}

#[tokio::test]
async fn only_subscription_connectors_sign_in() {
    let (engine, directory) = engine_with_pi("keys", "exit 0\n", SIGN_IN_TIMEOUT).await;
    for connector in ["claude-api", "opencode-go", "github", "pi", "nope"] {
        assert!(start(&engine, connector).await.is_err(), "{connector}");
    }
    assert!(status(&engine, &ID("not-a-uuid".into())).is_err());
    let _ = fs::remove_dir_all(directory);
}

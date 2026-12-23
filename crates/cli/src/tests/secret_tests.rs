use super::*;
use std::path::Path;

/// `up` starts its runner with these arguments; the token goes in the
/// environment, never here, where `ps` would show it.
#[test]
fn the_runner_started_by_up_gets_no_token_argument() {
    let args = runner_args(Path::new("/data"), "http://127.0.0.1:1234");
    assert!(!args.iter().any(|arg| arg.contains("token")), "{args:?}");
    let at = args.iter().position(|arg| arg == "--server").unwrap();
    assert_eq!(args[at + 1], "http://127.0.0.1:1234");
}

#[test]
fn the_end_to_end_loop_hands_its_runner_the_token_by_environment() {
    let script = include_str!("../../../../tests/e2e/loop.sh");
    let line = script
        .lines()
        .find(|line| line.contains("hulahoop\" runner"))
        .expect("loop.sh starts a runner");
    assert!(!line.contains("--token"), "{line}");
    assert!(line.contains("--server"), "still the remote way: {line}");
    assert!(
        script.contains("HULAHOOP_TOKEN="),
        "token goes by environment"
    );
}

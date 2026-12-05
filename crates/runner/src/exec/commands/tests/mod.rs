use super::*;
use std::env;

#[test]
fn a_run_with_no_repository_records_nothing() {
    let recorded = Recorded::from_spec(&json!({ "repository": null }));
    assert_eq!(recorded, Recorded::default());
}

#[test]
fn the_section_is_read_as_sent() {
    let recorded = Recorded::from_spec(&json!({ "repository": {
        "environment": "host",
        "setup_command": "make deps",
        "format_command": "",
        "fill_from": ["Makefile"],
    }}));
    assert_eq!(recorded.environment.as_deref(), Some("host"));
    assert_eq!(recorded.setup, "make deps");
    assert_eq!(recorded.format, "");
    assert_eq!(recorded.fill_from, ["Makefile"]);
}

#[test]
fn the_programs_are_the_first_word_of_each_line() {
    let recorded = Recorded {
        setup: "make deps\n\n# a comment\n./scripts/x\nFOO=1 make\n  npm ci".to_string(),
        format: "cargo fmt".to_string(),
        ..Recorded::default()
    };
    assert_eq!(recorded.programs(), ["make", "npm", "cargo"]);
}

#[test]
fn a_file_outside_the_tree_is_never_read() {
    assert!(inside_tree("Makefile"));
    assert!(inside_tree("./scripts/setup.sh"));
    assert!(!inside_tree("../secret"));
    assert!(!inside_tree("/etc/passwd"));
}

#[test]
fn the_tail_of_a_log_keeps_its_order() {
    let dir = env::temp_dir().join(format!("hh-log-tail-{}", uuid::Uuid::now_v7()));
    fs::create_dir_all(&dir).unwrap();
    let log = dir.join("setup.log");
    fs::write(&log, "one\ntwo\nthree\n").unwrap();
    assert_eq!(log_tail(&log, 2), "two\nthree");
    assert_eq!(log_tail(&log, 20), "one\ntwo\nthree");
    let _ = fs::remove_dir_all(dir);
}

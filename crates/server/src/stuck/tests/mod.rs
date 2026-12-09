//! The wording of a reading and the material the model is shown. The
//! engine's tests (`engine/tests/stuck_reason.rs`) cover asking and the note.

use super::material::{Material, Place, Sources};
use super::questions::questions;
use super::*;
use chrono::Utc;
use hulahoop_core::redact::Redactor;
use serde_json::{json, Value};
use uuid::Uuid;

const SECRET: &str = "sk-test-0123456789abcdefghijklmnopqrstuv";

fn reading(action: Option<&str>) -> RunReading {
    RunReading {
        run_id: Uuid::now_v7(),
        cause: "conflict".to_string(),
        quote: "CONFLICT (content): Merge conflict in Cargo.lock".to_string(),
        quote_from: "setup_log".to_string(),
        action: action.map(str::to_string),
        model: "typesafe/jev-1.14".to_string(),
        probability: 0.912,
        created_at: Utc::now(),
    }
}

fn knowing_the_secret() -> Redactor {
    let redactor = Redactor::default();
    redactor.learn(&json!(SECRET));
    redactor
}

fn gather(error: &str, setup_log: &str, run_log: &str) -> Material {
    let sources = Sources {
        error,
        setup_log,
        run_log,
    };
    Material::gather(&sources, &knowing_the_secret())
}

#[test]
fn the_head_names_the_reader_the_cause_the_line_and_the_action() {
    assert_eq!(
        head(&reading(Some("resume"))),
        "**Why, as Jev reads it (0.91):** A file was left in a version-control conflict. \
         It points at this line of the setup log:\n\n\
         > CONFLICT (content): Merge conflict in Cargo.lock\n\n\
         Resume the task to run the turn again.\n\n---\n\n"
    );
}

#[test]
fn a_head_without_a_sure_action_has_no_action_sentence() {
    let head = head(&reading(None));
    assert!(head.ends_with("Cargo.lock\n\n---\n\n"), "{head}");
}

#[test]
fn an_unknown_cause_reads_as_other_and_an_unknown_action_as_none() {
    assert_eq!(
        cause_sentence("gremlins"),
        "The run stopped for a reason outside Hulahoop's list."
    );
    assert_eq!(action_sentence("pray"), None);
}

#[test]
fn every_cause_and_action_is_offered_with_every_line_and_none() {
    let material = gather("it failed\nfirst\nsecond", "setup ran", "");
    let asked = questions(&material);
    for cause in &CAUSES {
        assert!(asked["stuck_cause"]["criteria"][cause.key].is_string());
    }
    for action in &ACTIONS {
        assert!(asked["stuck_action"]["criteria"][action.key].is_string());
    }
    let lines = asked["stuck_line"]["criteria"].as_object().unwrap();
    let keys: Vec<&str> = lines.keys().map(String::as_str).collect();
    assert_eq!(keys.len(), 5, "{keys:?}");
    for key in ["e", "s01", "o01", "o02", "none"] {
        assert!(lines.contains_key(key), "{key}: {keys:?}");
    }
    assert_eq!(lines["o02"], Value::from("second"));
}

#[test]
fn lines_are_keyed_by_place_without_blanks_or_repeats() {
    let material = gather(
        "it failed\n\nsame line\nown line",
        "one\n\nsame line\n",
        "never read",
    );
    let keyed: Vec<(&str, &str, Place)> = material
        .lines()
        .iter()
        .map(|line| (line.key.as_str(), line.text.as_str(), line.place))
        .collect();
    assert_eq!(
        keyed,
        [
            ("e", "it failed", Place::Error),
            ("s01", "one", Place::SetupLog),
            ("s02", "same line", Place::SetupLog),
            ("o01", "own line", Place::Output),
        ]
    );
    assert_eq!(
        material.state(),
        "Error\ne: it failed\n\nSetup log (last lines)\ns01: one\ns02: same line\n\n\
         Output (last lines)\no01: own line\n"
    );
}

#[test]
fn only_the_last_lines_are_shown_and_the_run_log_stands_in_for_missing_output() {
    let setup: String = (1..=30).map(|n| format!("setup {n}\n")).collect();
    let log: String = (1..=30).map(|n| format!("log {n}\n")).collect();
    let material = gather("the runner stopped heartbeating", &setup, &log);
    let lines = material.lines();
    assert_eq!(lines.len(), 1 + 20 + 15);
    assert_eq!(material.line("s01").unwrap().text, "setup 11");
    assert_eq!(material.line("o01").unwrap().text, "log 16");
    assert_eq!(material.line("o15").unwrap().text, "log 30");
    assert!(material.line("s21").is_none());
}

#[test]
fn a_secret_is_redacted_before_a_long_line_is_cut() {
    let long = format!("{}{SECRET} tail", "x".repeat(280));
    let material = gather(&format!("token {SECRET}"), &long, "");
    let state = material.state();
    assert!(!state.contains(&SECRET[..20]), "{state}");
    assert_eq!(material.line("e").unwrap().text, "token [redacted]");
    let cut = &material.line("s01").unwrap().text;
    assert_eq!(cut.chars().count(), 295);
    assert!(cut.ends_with("[redacted] tail"), "{cut}");
}

#[test]
fn a_run_that_left_nothing_gives_no_material() {
    assert!(gather("", "\n \n", "").is_empty());
}

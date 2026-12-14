//! The `## Notes` section, the payload's record of it, and what the decision
//! model is asked.

use chrono::{TimeZone, Utc};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::decision;
use crate::lumi::notes::{state, GivenNotes, LeftOut, Pick, FIRST_LINE_CHARS};
use crate::services::memories::LumiNote;

fn note(scope: &str, of: Option<&str>, title: &str) -> LumiNote {
    LumiNote {
        id: Uuid::now_v7(),
        scope: scope.into(),
        of: of.map(Into::into),
        kind: "fact".into(),
        title: title.into(),
        body: format!("{title}, in a body."),
        updated_at: Utc.with_ymd_and_hms(2026, 12, 14, 9, 30, 0).unwrap(),
    }
}

fn given(about_you: Vec<LumiNote>, shared: Vec<LumiNote>, left_out: LeftOut) -> GivenNotes {
    GivenNotes {
        about_you,
        shared,
        left_out,
        chosen_by: "search",
        pick: None,
    }
}

fn section_json(rendered: &str) -> Value {
    let body = rendered
        .strip_prefix("\n## Notes\n\n```json\n")
        .and_then(|rest| rest.strip_suffix("\n```\n"))
        .unwrap_or_else(|| panic!("a fenced Notes section: {rendered:?}"));
    serde_json::from_str(body).unwrap()
}

#[test]
fn nothing_given_and_nothing_left_out_renders_nothing() {
    let none = given(Vec::new(), Vec::new(), LeftOut::default());
    assert_eq!(none.render().unwrap(), "");
    let left_out = LeftOut {
        about_you: 0,
        shared: 3,
    };
    let counted = given(Vec::new(), Vec::new(), left_out);
    let section = section_json(&counted.render().unwrap());
    assert_eq!(section["left_out"], json!({"about_you": 0, "shared": 3}));
}

#[test]
fn the_section_has_the_contracts_keys_and_values() {
    let own = note("person", None, "Short replies");
    let shared = note("project", Some("Alpha"), "Deploys go to Alpha first");
    let notes = given(vec![own.clone()], vec![shared.clone()], LeftOut::default());
    let section = section_json(&notes.render().unwrap());
    assert_eq!(
        section["about_you"],
        json!([{"id": own.id, "kind": "fact", "title": "Short replies",
                "body": "Short replies, in a body.", "updated": "2026-12-14T09:30:00Z"}])
    );
    assert_eq!(section["shared"][0]["scope"], "project");
    assert_eq!(section["shared"][0]["of"], "Alpha");
    assert_eq!(section["shared"][0]["id"], json!(shared.id));
    assert_eq!(section["left_out"], json!({"about_you": 0, "shared": 0}));
}

#[test]
fn the_record_lists_own_then_shared_ids_and_the_pick() {
    let (own, shared) = (note("person", None, "a"), note("workspace", None, "b"));
    let mut notes = given(vec![own.clone()], vec![shared.clone()], LeftOut::default());
    notes.chosen_by = "decision_model";
    notes.pick = Some(Pick {
        model: "typesafe/jev-1.14".into(),
        latency_ms: 120,
        cost_usd: Some(0.0001),
        error: None,
    });
    assert_eq!(
        notes.record(),
        json!({"given": [own.id, shared.id], "left_out": {"about_you": 0, "shared": 0},
               "chosen_by": "decision_model",
               "pick": {"model": "typesafe/jev-1.14", "latency_ms": 120,
                        "cost_usd": 0.0001, "error": null}})
    );
}

#[test]
fn note_questions_ask_one_noul_per_note_in_order() {
    let candidates = vec![
        ("fact".to_string(), "First".to_string(), "One.".to_string()),
        (
            "decision".to_string(),
            "Second".to_string(),
            "Two.".to_string(),
        ),
    ];
    let questions = decision::note_questions(&candidates);
    let keys: Vec<&String> = questions.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["n1", "n2"]);
    assert_eq!(questions["n2"]["type"], "noul");
    assert_eq!(
        questions["n2"]["instructions"],
        "A person asked an assistant the question in the text. Would this saved note change or inform a good answer? Note (decision): Second. Two."
    );
    assert!(decision::note_questions(&[])
        .as_object()
        .unwrap()
        .is_empty());
}

#[test]
fn the_state_is_the_question_and_what_is_looked_at_cut_to_four_thousand() {
    assert_eq!(state("Why?", None), "Why?");
    assert_eq!(state("Why?", Some("HUL-3")), "Why?\n\nLooking at: HUL-3");
    let long = "é".repeat(5_000);
    assert_eq!(state(&long, None).chars().count(), 4_000);
    assert_eq!(FIRST_LINE_CHARS, 160);
}

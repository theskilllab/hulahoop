//! `fixtures/inbox-rule.json` is shared with the app's Inbox test: both sides
//! read the same cases, so the server notifies of exactly what the Inbox lists.

use crate::push::rule::{waiting, Item};
use crate::services::issues::Waits;
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use uuid::Uuid;

fn cases() -> Vec<Value> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/inbox-rule.json");
    let fixture: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    fixture["cases"].as_array().unwrap().clone()
}

/// The facts a case names, as `waiting_in` reads them: a parent blocked
/// through its sub-tasks left no status and has no pin, and a task is a
/// parent when the case says it has sub-tasks.
fn waits(id: Uuid, task: &Value) -> Waits {
    let through_sub_tasks = task["waits_on_sub_tasks"].as_bool().unwrap();
    let pinned_author = task["pinned_author"].as_str().map(str::to_string);
    Waits {
        id,
        status: task["status"].as_str().unwrap().to_string(),
        left_a_status: !through_sub_tasks,
        pinned: pinned_author.is_some(),
        pinned_author,
        is_parent: task["has_sub_tasks"].as_bool().unwrap(),
        lumi_asks: task["lumi_question"].as_bool().unwrap(),
    }
}

fn expected(id: Uuid, items: &Value) -> HashSet<(String, String)> {
    let items = items.as_array().unwrap().iter();
    items
        .map(|item| {
            let item_id = match item["id"].as_str().unwrap() {
                "task" => id.to_string(),
                "ask" => format!("ask:{id}"),
                other => panic!("the fixture names an item {other}"),
            };
            (item_id, item["kind"].as_str().unwrap().to_string())
        })
        .collect()
}

#[test]
fn the_rule_gives_what_the_fixture_lists_for_every_case() {
    let cases = cases();
    assert!(cases.len() >= 16, "the fixture lost cases");
    for case in cases {
        let id = Uuid::now_v7();
        let got: HashSet<(String, String)> = waiting(&waits(id, &case["task"]))
            .into_iter()
            .map(|(item, kind)| {
                let item = serde_json::to_value(&item).unwrap();
                let kind = serde_json::to_value(kind).unwrap();
                (
                    item.as_str().unwrap().to_string(),
                    kind.as_str().unwrap().to_string(),
                )
            })
            .collect();
        assert_eq!(got, expected(id, &case["items"]), "{}", case["name"]);
    }
}

#[test]
fn an_item_is_a_task_id_or_lumis_question_on_one() {
    let id = Uuid::now_v7();
    assert_eq!(
        serde_json::to_value(Item::task(id)).unwrap(),
        id.to_string()
    );
    assert_eq!(
        serde_json::to_value(Item::ask(id)).unwrap(),
        format!("ask:{id}")
    );
}

//! The relay refuses any key it does not know, so what is serialised is the
//! whole of what leaves the server: no title, no free text.

use super::*;
use crate::push::message::{badge, Device, Message, MAX_DEVICES};
use crate::push::rule::{Item, Kind};
use crate::services::push_devices::PushDevice;

fn keys(value: &Value) -> Vec<String> {
    let mut keys: Vec<String> = value.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    keys
}

fn device(sound: bool) -> PushDevice {
    PushDevice {
        id: Uuid::now_v7(),
        user_id: Uuid::now_v7(),
        workspace_id: Uuid::now_v7(),
        platform: "apple".into(),
        token: TOKEN_A.into(),
        environment: Some("production".into()),
        sound,
    }
}

#[test]
fn a_message_has_exactly_kind_item_badge_and_devices() {
    let id = Uuid::now_v7();
    let message = Message {
        kind: Kind::Review,
        item: Item::task(id),
        badge: badge(3),
        devices: vec![Device::from(&device(true))],
    };
    let value = serde_json::to_value(&message).unwrap();
    assert_eq!(keys(&value), ["badge", "devices", "item", "kind"]);
    assert_eq!(value["kind"], "review");
    assert_eq!(value["item"], id.to_string());
    assert_eq!(value["badge"], 3);
    let device = &value["devices"][0];
    assert_eq!(keys(device), ["environment", "platform", "token"]);
    assert_eq!(device["platform"], "apple");
    assert_eq!(device["token"], TOKEN_A);
    assert_eq!(device["environment"], "production");
}

#[test]
fn sound_is_sent_only_when_it_is_off() {
    let quiet = serde_json::to_value(Device::from(&device(false))).unwrap();
    assert_eq!(keys(&quiet), ["environment", "platform", "sound", "token"]);
    assert_eq!(quiet["sound"], false);
    let loud = serde_json::to_value(Device::from(&device(true))).unwrap();
    assert!(loud.get("sound").is_none(), "{loud}");
}

#[test]
fn the_kinds_are_the_relays_words() {
    let kinds = [
        Kind::Question,
        Kind::Ask,
        Kind::Stopped,
        Kind::Review,
        Kind::Done,
    ];
    let words: Vec<Value> = kinds
        .map(|kind| serde_json::to_value(kind).unwrap())
        .to_vec();
    assert_eq!(words, ["question", "ask", "stopped", "review", "done"]);
}

#[test]
fn the_badge_stops_at_99999() {
    assert_eq!(badge(0), 0);
    assert_eq!(badge(4), 4);
    assert_eq!(badge(99_999), 99_999);
    assert_eq!(badge(250_000), 99_999);
}

/// An `Item` is built from an id only, so no text a person wrote can reach the
/// relay through it. The compiler cannot be asked what a type lacks, so the
/// source is: a private field, and no `From`, `FromStr` or `Deserialize` for it.
#[test]
fn an_item_has_no_constructor_that_takes_text() {
    let source = include_str!("../rule.rs");
    let lines: Vec<&str> = source.lines().collect();
    let at = lines
        .iter()
        .position(|line| line.contains("struct Item(String)"));
    let at = at.expect("Item is not a struct with a private String");
    let derives = lines[at.saturating_sub(3)..at].join(" ");
    assert!(!derives.contains("Deserialize"), "Item derives Deserialize");
    for line in &lines {
        let way_in = line.contains("From") || line.contains("Deserialize");
        assert!(
            !(way_in && line.contains("for Item")),
            "a way in from text: {line}"
        );
    }
}

#[tokio::test]
async fn twenty_one_devices_make_two_sends() {
    assert_eq!(MAX_DEVICES, 20);
    let world = world().await;
    for n in 2..=21 {
        assert_eq!(world.put_device(&format!("{n:064x}")).await, 204);
    }
    let task = world.task("Review me").await;
    world.observe().await;
    world
        .engine
        .move_to(task, IssueStatus::InReview)
        .await
        .unwrap();
    world.observe().await;
    let sends = world.sends();
    assert_eq!(sends.len(), 2, "{sends:?}");
    assert_eq!(sends[0]["devices"].as_array().unwrap().len(), 20);
    assert_eq!(sends[1]["devices"].as_array().unwrap().len(), 1);
    assert_eq!(
        sends[0]["devices"][0]["token"], TOKEN_A,
        "devices go in the order they came"
    );
}

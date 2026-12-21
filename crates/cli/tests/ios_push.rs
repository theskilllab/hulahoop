//! Guards what push notifications need in the iOS project and nowhere else. The
//! `aps-environment` entitlement and the plugin's capability are only read by an
//! iOS build, which the agent machine never compiles, and `tauri ios init`
//! writes an empty entitlements file over ours: without these tests a
//! regeneration would drop them unseen until a device stops hearing of the Inbox.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

const SHELL: &str = "apps/desktop/src-tauri";
const ENTITLEMENTS: &str = "gen/apple/hulahoop-desktop_iOS/hulahoop-desktop_iOS.entitlements";
const SEE: &str = "see docs/IOS.md, \"Push notifications\"";

fn shell() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(SHELL)
}

fn read(relative: &str) -> String {
    let path = shell().join(relative);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path:?}: {e}"))
}

fn json(relative: &str) -> Value {
    serde_json::from_str(&read(relative)).unwrap_or_else(|e| panic!("parse {relative}: {e}"))
}

/// The inline capabilities of a Tauri configuration, empty when it has none.
fn capabilities(config: &Value) -> Vec<Value> {
    config
        .pointer("/app/security/capabilities")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn holds_notifications_for_main(capability: &Value) -> bool {
    let has = |key: &str, wanted: &str| {
        capability[key]
            .as_array()
            .is_some_and(|values| values.iter().any(|value| value == wanted))
    };
    has("windows", "main") && has("permissions", "notifications:default")
}

#[test]
fn the_ios_app_is_entitled_to_push_notifications() {
    let plist: String = read(ENTITLEMENTS).split_whitespace().collect();
    assert!(
        plist.contains("<key>aps-environment</key><string>development</string>"),
        "{ENTITLEMENTS} has no `aps-environment` = `development`; a regeneration \
         empties the file, write the key back ({SEE})"
    );
}

#[test]
fn the_xcode_project_still_names_the_entitlements_file() {
    let spec = read("gen/apple/project.yml");
    assert!(
        spec.contains("hulahoop-desktop_iOS/hulahoop-desktop_iOS.entitlements"),
        "project.yml no longer names the entitlements file, so the app is signed \
         without `aps-environment` ({SEE})"
    );
}

#[test]
fn the_ios_configuration_lets_the_main_window_use_notifications() {
    let config = json("tauri.ios.conf.json");
    assert!(
        capabilities(&config)
            .iter()
            .any(holds_notifications_for_main),
        "tauri.ios.conf.json has no capability for window `main` holding \
         `notifications:default`; without it every plugin call is refused ({SEE})"
    );
}

#[test]
fn the_desktop_configuration_has_no_notifications_capability() {
    let config = json("tauri.conf.json");
    assert!(
        !capabilities(&config)
            .iter()
            .any(holds_notifications_for_main),
        "tauri.conf.json grants `notifications:default`, a permission of a plugin \
         the Mac and Linux builds do not have; it belongs in tauri.ios.conf.json ({SEE})"
    );
}

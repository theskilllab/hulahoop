use serde_json::{json, Value};
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{
    get_ipc_response, mock_builder, mock_context, noop_assets, MockRuntime, INVOKE_KEY,
};
use tauri::webview::InvokeRequest;
use tauri::{WebviewWindow, WebviewWindowBuilder};

use super::builder;
use super::push::environment;
use crate::links::web_address;

/// Every command only the desktop shell registers. None of them may answer on a phone.
const DESKTOP_COMMANDS: [&str; 10] = [
    "connection",
    "start_drag",
    "set_traffic_lights",
    "play_sound",
    "set_theme_menu",
    "set_status",
    "update_check",
    "update_download",
    "update_install",
    "app_version",
];

/// A window of the mobile shell, built with the mock runtime so it runs on any host.
fn mobile_window() -> WebviewWindow<MockRuntime> {
    let app = builder(mock_builder())
        .build(mock_context(noop_assets()))
        .expect("the mobile shell builds");
    WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .expect("a window opens")
}

fn call(window: &WebviewWindow<MockRuntime>, command: &str) -> Result<Value, Value> {
    call_with(window, command, json!({}))
}

fn call_with(
    window: &WebviewWindow<MockRuntime>,
    command: &str,
    args: Value,
) -> Result<Value, Value> {
    let request = InvokeRequest {
        cmd: command.into(),
        callback: CallbackFn(0),
        error: CallbackFn(1),
        url: "tauri://localhost".parse().expect("a valid url"),
        body: InvokeBody::Json(args),
        headers: Default::default(),
        invoke_key: INVOKE_KEY.to_string(),
    };
    get_ipc_response(window, request)
        .map(|body| body.deserialize::<Value>().expect("a JSON answer"))
}

// Without this the refusals below would also pass on a shell that refuses everything.
#[test]
fn shell_info_answers_mobile() {
    let window = mobile_window();
    assert_eq!(call(&window, "shell_info"), Ok(json!({ "kind": "mobile" })));
}

#[test]
fn no_desktop_command_is_registered() {
    let window = mobile_window();
    for command in DESKTOP_COMMANDS {
        let refusal = call(&window, command).expect_err(command);
        let message = refusal.as_str().unwrap_or_default();
        assert!(
            message.contains("not found") && message.contains(command),
            "{command} was answered or refused for another reason: {refusal}"
        );
    }
}

#[test]
fn push_environment_answers_the_build_s_apns_host() {
    let window = mobile_window();
    let expected = environment(cfg!(debug_assertions));
    assert_eq!(call(&window, "push_environment"), Ok(json!(expected)));
}

// A debug build's device token belongs to APNs' sandbox host, a release build's to production.
#[test]
fn environment_is_sandbox_for_a_debug_build_and_production_otherwise() {
    assert_eq!(environment(true), "sandbox");
    assert_eq!(environment(false), "production");
}

#[test]
fn set_dock_badge_is_answered_on_a_phone() {
    let window = mobile_window();
    assert_eq!(
        call_with(&window, "set_dock_badge", json!({ "count": 3 })),
        Ok(Value::Null)
    );
}

/// Addresses a page must never hand to the system: a local file, a script, another app.
const NOT_WEB_ADDRESSES: [&str; 5] = [
    "file:///etc/passwd",
    "javascript:alert(1)",
    "mailto:a@example.com",
    "HTTPS://example.com",
    "",
];

#[test]
fn open_url_refuses_what_is_not_a_web_address_as_the_desktop_does() {
    let window = mobile_window();
    for url in NOT_WEB_ADDRESSES {
        let message = format!("{url} is not a web address");
        assert_eq!(
            call_with(&window, "open_url", json!({ "url": url })),
            Err(json!(message)),
            "{url:?}"
        );
        assert_eq!(web_address(url), Err(message), "{url:?}");
    }
}

// No test can open a browser; this proves the command is there and lets a web address past the rule.
#[test]
fn open_url_answers_a_web_address() {
    let window = mobile_window();
    let refusal = call_with(
        &window,
        "open_url",
        json!({ "url": "https://github.com/acme/hulahoop/pull/1" }),
    )
    .expect_err("the test host has no browser");
    let message = refusal.as_str().unwrap_or_default();
    assert!(
        message.starts_with("cannot open https://") && !message.contains("not found"),
        "open_url was not answered by the mobile shell: {refusal}"
    );
}

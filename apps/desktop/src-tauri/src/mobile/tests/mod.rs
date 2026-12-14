use serde_json::{json, Value};
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{
    get_ipc_response, mock_builder, mock_context, noop_assets, MockRuntime, INVOKE_KEY,
};
use tauri::webview::InvokeRequest;
use tauri::{WebviewWindow, WebviewWindowBuilder};

use super::builder;

/// Every command the desktop shell registers. None of them may answer on a phone.
const DESKTOP_COMMANDS: [&str; 12] = [
    "connection",
    "start_drag",
    "set_traffic_lights",
    "open_url",
    "play_sound",
    "set_theme_menu",
    "set_status",
    "set_dock_badge",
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
    let request = InvokeRequest {
        cmd: command.into(),
        callback: CallbackFn(0),
        error: CallbackFn(1),
        url: "tauri://localhost".parse().expect("a valid url"),
        body: InvokeBody::default(),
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

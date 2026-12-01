//! The main window, brought back from wherever it is.

use tauri::{AppHandle, Manager};

/// Shows, restores and focuses the main window. Closing it only hides it on
/// macOS, so anything that opens a place in it calls this first.
pub fn show_main(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let _ = window.show();
    let _ = window.unminimize();
    let _ = window.set_focus();
}

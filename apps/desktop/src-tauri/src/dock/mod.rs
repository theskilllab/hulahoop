//! The Inbox count on the app's icon: the Dock badge on macOS, the icon's
//! badge on iPhone and iPad.
//!
//! The page decides the number (`apps/desktop/src/dockBadge.ts`) and hands it
//! over with `set_dock_badge`; this module only puts it on the icon.

#[cfg(test)]
mod tests;

use tauri::{AppHandle, Manager, Runtime};

/// What the icon carries for `count`: nothing at zero, else the true number.
pub(crate) fn badge(count: u32) -> Option<i64> {
    (count > 0).then_some(i64::from(count))
}

/// Puts the Inbox count on the app's icon, or clears it at zero. The main
/// window still exists while hidden, so this works with the app in the
/// background.
#[tauri::command]
pub fn set_dock_badge<R: Runtime>(app: AppHandle<R>, count: u32) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    // A platform without an icon badge refuses; the sidebar still shows the count.
    let _ = window.set_badge_count(badge(count));
}

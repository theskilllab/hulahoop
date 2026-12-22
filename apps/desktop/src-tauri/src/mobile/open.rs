//! Opens a web address in the system browser, as the desktop's `open_url`
//! does, under the same rule.

use tauri::{AppHandle, Runtime};
#[cfg(target_os = "ios")]
use tauri_plugin_opener::OpenerExt;

use crate::links;

/// Opens `url` in the system browser when it is a web address.
#[tauri::command]
pub async fn open_url<R: Runtime>(app: AppHandle<R>, url: String) -> Result<(), String> {
    links::web_address(&url)?;
    hand_over(&app, url)
}

#[cfg(target_os = "ios")]
fn hand_over<R: Runtime>(app: &AppHandle<R>, url: String) -> Result<(), String> {
    // `None` opens the system browser; "inAppBrowser" would open a sheet inside the app.
    app.opener()
        .open_url(url.as_str(), None::<&str>)
        .map_err(|error| format!("cannot open {url}: {error}"))
}

// Claiming success here would say a link opened when nothing did.
#[cfg(not(target_os = "ios"))]
fn hand_over<R: Runtime>(_app: &AppHandle<R>, url: String) -> Result<(), String> {
    Err(format!(
        "cannot open {url}: this build has no browser to open it in"
    ))
}

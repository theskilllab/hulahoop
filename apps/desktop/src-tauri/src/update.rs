//! The app's own updates: asking the release for a newer version, downloading
//! it with its signature checked, and installing it. The page decides when; the
//! shell does the work, so the install cannot happen without the shell stopping
//! its server and runner first.

use std::env;
use std::sync::Mutex;

use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, State, Url};
use tauri_plugin_updater::{Error, Update, UpdaterExt};

use crate::desktop::stop_children;

/// Set at run time to read `latest.json` from somewhere else. The download is
/// still checked against the built-in key, so this only helps testing.
const ENDPOINT_OVERRIDE: &str = "HULAHOOP_UPDATE_ENDPOINT";

/// The update the last check found, and its archive once downloaded.
#[derive(Default)]
pub struct Pending(Mutex<Slot>);

#[derive(Default)]
struct Slot {
    update: Option<Update>,
    bytes: Option<Vec<u8>>,
}

/// A newer version, what it needs of the server (`needs` in `latest.json`) and
/// its release notes (`notes`, which the updater hands over as the body).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Offer {
    version: String,
    needs: Value,
    notes: Option<String>,
}

/// Why an update was not downloaded or installed; the page words it.
#[derive(Serialize, Debug)]
#[serde(rename_all = "lowercase")]
pub enum FailureKind {
    Signature,
    Download,
    Install,
    /// No update is pending: the page checks again.
    None,
}

/// What `update_download` and `update_install` reject with.
#[derive(Serialize, Debug)]
pub struct UpdateFailure {
    kind: FailureKind,
    message: String,
}

impl UpdateFailure {
    fn new(kind: FailureKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    fn nothing_pending() -> Self {
        Self::new(FailureKind::None, "no update is pending")
    }

    /// A signature that cannot be read or does not match is `Signature`; any
    /// other error is `otherwise`.
    fn from_error(error: Error, otherwise: FailureKind) -> Self {
        let kind = match error {
            Error::Minisign(_)
            | Error::Base64(_)
            | Error::SignatureUtf8(_)
            | Error::SignedVersionMismatch { .. }
            | Error::MissingSignedVersion => FailureKind::Signature,
            _ => otherwise,
        };
        Self::new(kind, error.to_string())
    }
}

/// An app built without the updater's public key (a debug build, a local
/// bundle, a fork) never asks for an update.
fn updates_enabled(app: &AppHandle) -> bool {
    if cfg!(debug_assertions) {
        return false;
    }
    let pubkey = app
        .config()
        .plugins
        .0
        .get("updater")
        .and_then(|updater| updater["pubkey"].as_str());
    pubkey.is_some_and(|key| !key.trim().is_empty())
}

async fn find_update(app: &AppHandle) -> Result<Option<Update>, String> {
    let mut builder = app.updater_builder();
    if let Some(endpoint) = env::var_os(ENDPOINT_OVERRIDE) {
        let url = Url::parse(&endpoint.to_string_lossy()).map_err(|error| error.to_string())?;
        builder = builder
            .endpoints(vec![url])
            .map_err(|error| error.to_string())?;
    }
    let updater = builder.build().map_err(|error| error.to_string())?;
    updater.check().await.map_err(|error| error.to_string())
}

/// The running version, the one the updater compares an offer against, so the
/// page can tell when an update has been installed.
#[tauri::command]
pub fn app_version(app: AppHandle) -> String {
    app.package_info().version.to_string()
}

/// Asks the release for a newer version; `None` when there is none, or when
/// this build does not update itself.
#[tauri::command]
pub async fn update_check(
    app: AppHandle,
    pending: State<'_, Pending>,
) -> Result<Option<Offer>, String> {
    if !updates_enabled(&app) {
        return Ok(None);
    }
    let found = find_update(&app).await?;
    let offer = found.as_ref().map(|update| Offer {
        version: update.version.clone(),
        needs: update.raw_json.get("needs").cloned().unwrap_or(Value::Null),
        notes: update.body.clone(),
    });
    let mut slot = pending.0.lock().unwrap();
    slot.update = found;
    slot.bytes = None;
    Ok(offer)
}

/// Downloads the pending update; the plugin refuses it when its signature does
/// not match the built-in key.
#[tauri::command]
pub async fn update_download(pending: State<'_, Pending>) -> Result<(), UpdateFailure> {
    let update = pending
        .0
        .lock()
        .unwrap()
        .update
        .clone()
        .ok_or_else(UpdateFailure::nothing_pending)?;
    let bytes = update
        .download(|_, _| {}, || {})
        .await
        .map_err(|error| UpdateFailure::from_error(error, FailureKind::Download))?;
    let mut slot = pending.0.lock().unwrap();
    // A check made during the download replaced the update these bytes belong to.
    match &slot.update {
        Some(current) if current.version == update.version => slot.bytes = Some(bytes),
        _ => return Err(UpdateFailure::nothing_pending()),
    }
    Ok(())
}

/// Installs the downloaded update, stops the server and runner, and restarts
/// the app. It does not return when it succeeds.
#[tauri::command]
pub async fn update_install(
    app: AppHandle,
    pending: State<'_, Pending>,
) -> Result<(), UpdateFailure> {
    let (update, bytes) = {
        let mut slot = pending.0.lock().unwrap();
        match (slot.update.clone(), slot.bytes.take()) {
            (Some(update), Some(bytes)) => (update, bytes),
            _ => return Err(UpdateFailure::nothing_pending()),
        }
    };
    update
        .install(&bytes)
        .map_err(|error| UpdateFailure::from_error(error, FailureKind::Install))?;
    stop_children(&app);
    app.restart()
}

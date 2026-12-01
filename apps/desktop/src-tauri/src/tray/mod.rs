//! The menu bar status item, created on macOS only.
//!
//! The page decides everything it shows (`apps/desktop/src/statusMenu.ts`) and
//! hands it over with `set_status`; this module only draws the icon, the
//! tooltip and the menu. A click on a row goes through `menu::on_event` like
//! any other menu item.

pub mod icon;
#[cfg(test)]
mod tests;

use icon::IconState;
use tauri::image::Image;
use tauri::menu::{Menu, MenuBuilder, MenuItem, MenuItemBuilder};
use tauri::tray::{TrayIcon, TrayIconBuilder};
use tauri::{AppHandle, Manager, Wry};

use crate::menu::command;

/// What the page wants the menu bar to show.
#[derive(serde::Deserialize)]
pub struct StatusSummary {
    state: IconState,
    /// Tooltip and accessibility label.
    label: String,
    sections: Vec<StatusSection>,
}

#[derive(serde::Deserialize)]
struct StatusSection {
    heading: String,
    rows: Vec<StatusRow>,
}

#[derive(serde::Deserialize)]
struct StatusRow {
    /// The menu id a click sends; none draws a greyed-out row.
    id: Option<String>,
    label: String,
}

/// The status item, kept so `set_status` can redraw it.
struct StatusTray(TrayIcon<Wry>);

fn image(state: IconState) -> Image<'static> {
    Image::new_owned(icon::rgba(state), icon::SIZE, icon::SIZE)
}

fn row(app: &AppHandle, row: &StatusRow) -> tauri::Result<MenuItem<Wry>> {
    match &row.id {
        Some(id) => MenuItemBuilder::with_id(id.as_str(), &row.label).build(app),
        None => MenuItemBuilder::new(&row.label).enabled(false).build(app),
    }
}

/// The menu for a summary: each section under a greyed-out heading, then the actions.
fn build_menu(app: &AppHandle, sections: &[StatusSection]) -> tauri::Result<Menu<Wry>> {
    let mut builder = MenuBuilder::new(app);
    for section in sections {
        builder = builder.item(
            &MenuItemBuilder::new(&section.heading)
                .enabled(false)
                .build(app)?,
        );
        for entry in &section.rows {
            builder = builder.item(&row(app, entry)?);
        }
        builder = builder.separator();
    }
    builder
        .item(&command(
            app,
            "status.new_task",
            "New Task",
            Some("CmdOrCtrl+N"),
        )?)
        .item(&command(
            app,
            "status.lumi",
            "Ask Lumi",
            Some("CmdOrCtrl+J"),
        )?)
        .separator()
        .item(&command(app, "status.open", "Open Hulahoop", None)?)
        // Not the predefined Quit: its click must reach `menu::on_event`.
        .item(&command(
            app,
            "status.quit",
            "Quit Hulahoop",
            Some("CmdOrCtrl+Q"),
        )?)
        .build()
}

/// Puts the status item in the menu bar, idle and with only the actions, until the page's first summary.
pub fn install(app: &AppHandle) -> tauri::Result<()> {
    let tray = TrayIconBuilder::with_id("status")
        .icon(image(IconState::Idle))
        .icon_as_template(true)
        .tooltip("Hulahoop")
        .menu(&build_menu(app, &[])?)
        .build(app)?;
    app.manage(StatusTray(tray));
    Ok(())
}

fn apply(app: &AppHandle, tray: &TrayIcon<Wry>, summary: &StatusSummary) -> tauri::Result<()> {
    // Plain `set_icon` drops the template flag.
    tray.set_icon_with_as_template(Some(image(summary.state)), true)?;
    tray.set_tooltip(Some(&summary.label))?;
    set_accessibility_label(tray, &summary.label);
    tray.set_menu(Some(build_menu(app, &summary.sections)?))
}

/// Redraws the status item from the page's summary. Without a status item (any
/// platform but macOS) it does nothing.
#[tauri::command]
pub fn set_status(app: AppHandle, summary: StatusSummary) -> Result<(), String> {
    let Some(tray) = app.try_state::<StatusTray>() else {
        return Ok(());
    };
    apply(&app, &tray.0, &summary).map_err(|error| error.to_string())
}

/// VoiceOver reads the button's accessibility label, which the tooltip does not set.
#[cfg(target_os = "macos")]
fn set_accessibility_label(tray: &TrayIcon<Wry>, label: &str) {
    let Ok(label) = std::ffi::CString::new(label) else {
        return;
    };
    let _ = tray.with_inner_tray_icon(move |inner| unsafe {
        use objc2::runtime::AnyObject;
        use objc2::{class, msg_send};
        let Some(item) = inner.ns_status_item() else {
            return;
        };
        // tray-icon speaks objc2 0.6 and the shell 0.5, so the item crosses as a raw pointer.
        // `item` is an owned `Retained<NSStatusItem>`; `&*item` derefs to the status item itself.
        let item = &*item as *const _ as *mut AnyObject;
        let button: *mut AnyObject = msg_send![item, button];
        if button.is_null() {
            return;
        }
        let text: *mut AnyObject =
            msg_send![class!(NSString), stringWithUTF8String: label.as_ptr()];
        if text.is_null() {
            return;
        }
        let _: () = msg_send![button, setAccessibilityLabel: text];
    });
}

#[cfg(not(target_os = "macos"))]
fn set_accessibility_label(_tray: &TrayIcon<Wry>, _label: &str) {}

//! The menu bar: Hulahoop, File, Edit, View, Go and Window.
//!
//! The shell only draws it. A click, or its key equivalent, goes to the webview
//! as a `hulahoop:menu` window event carrying the item's id, and the page runs
//! it (`apps/desktop/src/menu.ts`). The Theme submenu is filled by the page
//! through `set_theme_menu`, so `theme.ts` stays the one list of themes.

use tauri::menu::{
    CheckMenuItemBuilder, Menu, MenuBuilder, MenuEvent, MenuItemBuilder, PredefinedMenuItem,
    Submenu, SubmenuBuilder,
};
use tauri::{AppHandle, Manager, State, Wry};

use crate::window;

/// Go's destinations: id, label and key equivalent. ⌘1–⌘9 come first.
const GO_ITEMS: [(&str, &str, &str); 9] = [
    ("go.inbox", "Inbox", "CmdOrCtrl+1"),
    ("go.tasks", "Tasks", "CmdOrCtrl+2"),
    ("go.projects", "Projects", "CmdOrCtrl+3"),
    ("go.milestones", "Milestones", "CmdOrCtrl+4"),
    ("go.artifacts", "Artifacts", "CmdOrCtrl+5"),
    ("go.agents", "Agents", "CmdOrCtrl+6"),
    ("go.cost", "Cost Control", "CmdOrCtrl+7"),
    ("go.prs", "Pull Requests", "CmdOrCtrl+8"),
    ("go.activity", "Activity", "CmdOrCtrl+9"),
];

/// Go's destinations without a shortcut, below a separator.
const GO_MORE: [(&str, &str); 4] = [
    ("go.skills", "Skills"),
    ("go.routines", "Routines"),
    ("go.workflow", "Workflow"),
    ("go.connectors", "Connectors"),
];

/// Only these ids reach the page; predefined items are handled by the system.
/// `status.` ids come from the menu bar's status item (`tray`).
const FORWARDED_PREFIXES: [&str; 5] = ["new.", "view.", "go.", "theme:", "status."];

/// The Theme submenu, kept so `set_theme_menu` can refill it.
pub struct ThemeMenu(Submenu<Wry>);

#[derive(serde::Deserialize)]
pub struct ThemeEntry {
    id: String,
    label: String,
    group: String,
}

/// An item with an id and an optional key equivalent.
pub(crate) fn command(
    app: &AppHandle,
    id: &str,
    label: &str,
    accelerator: Option<&str>,
) -> tauri::Result<tauri::menu::MenuItem<Wry>> {
    let builder = MenuItemBuilder::with_id(id, label);
    match accelerator {
        Some(accelerator) => builder.accelerator(accelerator).build(app),
        None => builder.build(app),
    }
}

pub fn build(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let app_menu = SubmenuBuilder::new(app, "Hulahoop")
        .about(None)
        .item(&command(app, "whatsnew", "What's New", None)?)
        .separator()
        .item(&command(app, "settings", "Settings…", Some("CmdOrCtrl+,"))?)
        .separator()
        .services()
        .separator()
        .hide()
        .hide_others()
        .show_all()
        .separator()
        .quit()
        .build()?;

    let file = SubmenuBuilder::new(app, "File")
        .item(&command(app, "new.task", "New Task", Some("CmdOrCtrl+N"))?)
        .item(&command(app, "new.project", "New Project…", None)?)
        .item(&command(app, "new.milestone", "New Milestone…", None)?)
        .item(&command(app, "new.artifact", "New Artifact…", None)?)
        .separator()
        .close_window()
        .build()?;

    // Without these, ⌘C, ⌘V, ⌘X, ⌘A and ⌘Z stop working in text fields.
    let edit = SubmenuBuilder::new(app, "Edit")
        .undo()
        .redo()
        .separator()
        .cut()
        .copy()
        .paste()
        .select_all()
        .build()?;

    let theme = SubmenuBuilder::with_id(app, "theme", "Theme").build()?;
    let view = SubmenuBuilder::new(app, "View")
        .item(&command(
            app,
            "view.sidebar",
            "Toggle Sidebar",
            Some("Alt+CmdOrCtrl+S"),
        )?)
        .item(&command(
            app,
            "view.search",
            "Search…",
            Some("CmdOrCtrl+K"),
        )?)
        .item(&command(app, "view.lumi", "Ask Lumi", Some("CmdOrCtrl+J"))?)
        .separator()
        .item(&theme)
        .separator()
        .fullscreen()
        .build()?;

    let mut go = SubmenuBuilder::new(app, "Go");
    for (id, label, accelerator) in GO_ITEMS {
        go = go.item(&command(app, id, label, Some(accelerator))?);
    }
    go = go.separator();
    for (id, label) in GO_MORE {
        go = go.item(&command(app, id, label, None)?);
    }
    let go = go.build()?;

    let window = SubmenuBuilder::new(app, "Window")
        .minimize()
        .maximize()
        .build()?;

    app.manage(ThemeMenu(theme));
    MenuBuilder::new(app)
        .items(&[&app_menu, &file, &edit, &view, &go, &window])
        .build()
}

fn forwarded(id: &str) -> bool {
    id == "settings"
        || id == "whatsnew"
        || FORWARDED_PREFIXES
            .iter()
            .any(|prefix| id.starts_with(prefix))
}

/// The script that hands a menu id to the page, with the id as a JSON string.
fn dispatch_script(id: &str) -> Option<String> {
    let detail = serde_json::to_string(id).ok()?;
    Some(format!(
        "window.dispatchEvent(new CustomEvent(\"hulahoop:menu\", {{ detail: {detail} }}))"
    ))
}

pub fn on_event(app: &AppHandle, event: MenuEvent) {
    let id = event.id().as_ref();
    if id == "status.quit" {
        app.exit(0);
        return;
    }
    if !forwarded(id) {
        return;
    }
    // Closing the window only hides it, and a command must not act on a window nobody sees.
    if !id.starts_with("theme:") {
        window::show_main(app);
    }
    if id == "status.open" {
        return;
    }
    let (Some(window), Some(script)) = (app.get_webview_window("main"), dispatch_script(id)) else {
        return;
    };
    let _ = window.eval(script);
}

/// Refills the Theme submenu: one check item per theme, a separator between
/// groups, the current one checked.
#[tauri::command]
pub fn set_theme_menu(
    app: AppHandle,
    menu: State<'_, ThemeMenu>,
    themes: Vec<ThemeEntry>,
    current: String,
) -> Result<(), String> {
    fill_theme_menu(&app, &menu.0, &themes, &current).map_err(|error| error.to_string())
}

fn fill_theme_menu(
    app: &AppHandle,
    submenu: &Submenu<Wry>,
    themes: &[ThemeEntry],
    current: &str,
) -> tauri::Result<()> {
    for item in submenu.items()? {
        submenu.remove(&item)?;
    }
    let mut group: Option<&str> = None;
    for theme in themes {
        if group.is_some_and(|previous| previous != theme.group) {
            submenu.append(&PredefinedMenuItem::separator(app)?)?;
        }
        group = Some(&theme.group);
        let item = CheckMenuItemBuilder::with_id(format!("theme:{}", theme.id), &theme.label)
            .checked(theme.id == current)
            .build(app)?;
        submenu.append(&item)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forwards_only_page_commands() {
        for id in [
            "settings",
            "new.task",
            "view.lumi",
            "go.prs",
            "theme:mocha",
            "status.new_task",
            "status.task:x",
            "whatsnew",
        ] {
            assert!(forwarded(id), "{id}");
        }
        for id in ["about", "quit", "theme", "settings.extra", "whatsnew.x", ""] {
            assert!(!forwarded(id), "{id}");
        }
    }

    #[test]
    fn dispatch_embeds_the_id_as_json() {
        let script = dispatch_script("go.\"x\"</script>").unwrap();
        assert!(
            script.contains(r#"detail: "go.\"x\"</script>""#),
            "{script}"
        );
    }
}

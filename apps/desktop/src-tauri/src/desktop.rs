//! The desktop shell: it owns the server and the runner, and hands the webview a
//! port and a token. Nothing else crosses the boundary.

use std::path::{Path, PathBuf};
use std::process::{self, Child, Command, Stdio};
use std::sync::Mutex;
use tauri::{Manager, State};

use crate::info::{self, ShellKind};
use crate::update::{self, Pending};
#[cfg(target_os = "macos")]
use crate::window;
use crate::{dock, menu, server, sound, tray};

struct Shell {
    server: Mutex<Option<Child>>,
    runner: Mutex<Option<Child>>,
    /// Why the built-in server is not there, shown on the Connect screen.
    failure: Mutex<Option<String>>,
}

#[derive(serde::Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Connection {
    url: String,
    token: String,
    data_dir: String,
    label: String,
}

/// Dragging: the window has an overlay title bar and no decorated frame, so the
/// webview has to ask for a drag explicitly. Children of a drag region keep their
/// own clicks, which is why this is a command rather than a DOM attribute.
#[tauri::command]
fn start_drag(window: tauri::Window) {
    let _ = window.start_dragging();
}

/// On macOS the traffic lights live at the top-left corner, which is exactly where
/// the folded rail is. They are hidden with the rail's labels and come back with
/// them. Every other platform has no such buttons, so the command is a no-op.
#[tauri::command]
fn set_traffic_lights(window: tauri::Window, visible: bool) {
    #[cfg(target_os = "macos")]
    unsafe {
        use objc2::msg_send;
        use objc2::runtime::AnyObject;
        let Ok(ns_window) = window.ns_window() else { return };
        let ns_window = ns_window as *mut AnyObject;
        for kind in [0u64, 1, 2] {
            // NSWindowButton: 0 close, 1 miniaturise, 2 zoom
            let button: *mut AnyObject = msg_send![ns_window, standardWindowButton: kind];
            if !button.is_null() {
                let hidden: i8 = if visible { 0 } else { 1 };
                let _: () = msg_send![button, setHidden: hidden];
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (window, visible);
    }
}

/// The webview ignores `target="_blank"`: a link to GitHub has to be handed to
/// the system browser. Only web addresses go out, so a page can never use this
/// to launch a local file or program.
#[tauri::command]
fn open_url(url: String) -> Result<(), String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err(format!("{url} is not a web address"));
    }
    #[cfg(target_os = "macos")]
    let program = "open";
    #[cfg(not(target_os = "macos"))]
    let program = "xdg-open";
    let mut child = std::process::Command::new(program)
        .arg(&url)
        .spawn()
        .map_err(|error| format!("cannot open {url}: {error}"))?;
    // Reap it, so every opened link does not leave a zombie behind.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[tauri::command]
fn connection(shell: State<Shell>) -> Result<Connection, String> {
    if let Some(failure) = shell.failure.lock().unwrap().clone() {
        return Err(failure);
    }
    let dir = data_dir();
    let path = dir.join("connection.json");
    let raw = std::fs::read_to_string(&path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let value: serde_json::Value =
        serde_json::from_str(&raw).map_err(|error| format!("cannot parse connection.json: {error}"))?;
    let port = value["port"].as_u64().unwrap_or_default();
    Ok(Connection {
        url: value["url"]
            .as_str()
            .map(|url| url.to_string())
            .unwrap_or_else(|| format!("http://127.0.0.1:{port}")),
        token: value["token"].as_str().unwrap_or_default().to_string(),
        data_dir: value["data_dir"].as_str().unwrap_or_default().to_string(),
        label: "this machine".to_string(),
    })
}

/// macOS keeps application state in Application Support; the server makes the
/// same choice, but the shell passes it explicitly so both agree.
pub(crate) fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("HULAHOOP_DATA") {
        return PathBuf::from(dir);
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support/hulahoop")
    } else if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
        PathBuf::from(xdg).join("hulahoop")
    } else {
        home.join(".local/share/hulahoop")
    }
}

/// Bundled builds ship the binaries next to the app executable; a development
/// build can point at the cargo target directory instead.
/// One sidecar serves both roles: it is the same `hulahoop` executable that runs
/// `serve` or `runner` as a subcommand.
fn find_binary() -> Option<PathBuf> {
    if let Some(explicit) = std::env::var_os("HULAHOOP_BIN") {
        return Some(PathBuf::from(explicit));
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let sibling = dir.join("hulahoop");
    if sibling.exists() {
        return Some(sibling);
    }
    let resource = dir.join("../Resources").join("hulahoop");
    if resource.exists() {
        return Some(resource);
    }
    Some(PathBuf::from("hulahoop"))
}

fn spawn(args: &[&str], data_dir: &Path) -> Result<Child, String> {
    let binary = find_binary().ok_or_else(|| "cannot locate hulahoop".to_string())?;
    Command::new(&binary)
        .args(args)
        .env("HULAHOOP_DATA", data_dir)
        // The children end with the app, even a force-quit one; otherwise an
        // orphan server and runner meet a second runner on the next launch.
        .env("HULAHOOP_EXIT_WITH_PARENT", process::id().to_string())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("starting {}: {error}", binary.display()))
}

/// Builds and runs the desktop app: the window, menu, tray, updater and the
/// local server and runner it starts.
pub fn run() {
    tauri::Builder::default()
        .manage(Shell {
            server: Mutex::new(None),
            runner: Mutex::new(None),
            failure: Mutex::new(None),
        })
        .manage(Pending::default())
        .manage(ShellKind::Desktop)
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            connection,
            start_drag,
            set_traffic_lights,
            open_url,
            sound::play_sound,
            menu::set_theme_menu,
            tray::set_status,
            dock::set_dock_badge,
            update::update_check,
            update::update_download,
            update::update_install,
            update::app_version,
            info::shell_info,
        ])
        .menu(menu::build)
        .on_menu_event(menu::on_event)
        .setup(|app| {
            let dir = data_dir();
            std::fs::create_dir_all(&dir)?;
            let shell: State<Shell> = app.state();

            start_children(&shell, &dir)?;
            // Creating a tray elsewhere needs libappindicator, and a hidden window would have no way back.
            if cfg!(target_os = "macos") {
                tray::install(app.handle())?;
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // The window hides instead, so the page keeps the status item up to date.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if cfg!(target_os = "macos") {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("error while building the Hulahoop window")
        .run(|app, event| match event {
            // ⌘Q's predefined Quit ends in `Exit` without `ExitRequested`; the tray's Quit goes through both.
            tauri::RunEvent::ExitRequested { .. } | tauri::RunEvent::Exit => stop_children(app),
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen { .. } => window::show_main(app),
            _ => {}
        });
}

/// Starts the server unless one answers on `dir`, then the runner. A server
/// that cannot be started is recorded for the Connect screen rather than
/// failing setup, so the window still opens; a runner without a server would
/// point at nothing, so none is started then.
fn start_children(shell: &Shell, dir: &Path) -> Result<(), String> {
    let dir_arg = dir.to_string_lossy();
    match server::ensure(dir, || spawn(&["serve", "--data-dir", &dir_arg], dir)) {
        Ok(server) => *shell.server.lock().unwrap() = server,
        Err(reason) => {
            *shell.failure.lock().unwrap() =
                Some(format!("The built-in server did not start: {reason}"));
            return Ok(());
        }
    }
    let runner = spawn(&["runner"], dir)?;
    *shell.runner.lock().unwrap() = Some(runner);
    Ok(())
}

/// Stops the server and runner this shell started. Safe to call twice.
pub(crate) fn stop_children(app: &tauri::AppHandle) {
    let shell: State<Shell> = app.state();
    let _ = stop(&shell.runner);
    // A killed server leaves its connection.json behind. The next launch would
    // find out it is stale, but only after a failed probe; removing it is cheaper.
    if stop(&shell.server) {
        let _ = std::fs::remove_file(data_dir().join("connection.json"));
    }
}

/// Kills and reaps the child in `slot`; true when there was one.
fn stop(slot: &Mutex<Option<Child>>) -> bool {
    let Some(mut child) = slot.lock().unwrap().take() else {
        return false;
    };
    let _ = child.kill();
    let _ = child.wait();
    true
}

//! The mobile shell. It signs in to a server and has none of the desktop's
//! local server, menu, tray, sounds or updater. Its three commands are
//! `shell_info`, `set_dock_badge` for the icon's Inbox count and
//! `push_environment` for push notifications.

use tauri::{generate_handler, Builder, Runtime};

use crate::dock;
use crate::info::{self, ShellKind};

mod push;
#[cfg(test)]
mod tests;

/// The whole mobile shell: its state and its three commands. Generic over the
/// runtime so a test on any host can build it with the mock runtime.
pub fn builder<R: Runtime>(builder: Builder<R>) -> Builder<R> {
    builder
        .manage(ShellKind::Mobile)
        .invoke_handler(generate_handler![
            info::shell_info,
            dock::set_dock_badge,
            push::push_environment
        ])
}

/// Builds and runs the mobile app.
#[cfg(mobile)]
pub fn run() {
    let app = builder(Builder::default());
    // Added here, not in `builder`: the mock runtime of the tests cannot load the plugin.
    #[cfg(target_os = "ios")]
    let app = app.plugin(tauri_plugin_notifications::init());
    app.run(tauri::generate_context!())
        .expect("error while running the Hulahoop app");
}

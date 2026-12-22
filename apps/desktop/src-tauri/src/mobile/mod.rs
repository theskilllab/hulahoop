//! The mobile shell. It signs in to a server and has none of the desktop's
//! local server, menu, tray, sounds or updater. Its four commands are
//! `shell_info`, `set_dock_badge` for the icon's Inbox count,
//! `push_environment` for push notifications and `open_url` for a link that
//! leaves the app.

use tauri::{generate_handler, Builder, Runtime};

use crate::dock;
use crate::info::{self, ShellKind};

mod open;
mod push;
#[cfg(test)]
mod tests;

/// The whole mobile shell: its state and its four commands. Generic over the
/// runtime so a test on any host can build it with the mock runtime.
pub fn builder<R: Runtime>(builder: Builder<R>) -> Builder<R> {
    builder
        .manage(ShellKind::Mobile)
        .invoke_handler(generate_handler![
            info::shell_info,
            dock::set_dock_badge,
            push::push_environment,
            open::open_url
        ])
}

/// Builds and runs the mobile app.
#[cfg(mobile)]
pub fn run() {
    let app = builder(Builder::default());
    // Added here, not in `builder`: the mock runtime of the tests cannot load the plugins.
    #[cfg(target_os = "ios")]
    let app = app.plugin(tauri_plugin_notifications::init());
    // Its click script is off: `links.ts` already hands links to `open_url`, as on the Mac.
    #[cfg(target_os = "ios")]
    let app = app.plugin(
        tauri_plugin_opener::Builder::new()
            .open_js_links_on_click(false)
            .build(),
    );
    app.run(tauri::generate_context!())
        .expect("error while running the Hulahoop app");
}

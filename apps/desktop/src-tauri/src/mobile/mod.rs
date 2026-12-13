//! The mobile shell. It signs in to a server and nothing else: no local
//! server, menu, tray, dock, sounds or updater, so its one command is
//! `shell_info`.

use tauri::{generate_handler, Builder, Runtime};

use crate::info::{self, ShellKind};

#[cfg(test)]
mod tests;

/// The whole mobile shell: its state and its one command. Generic over the
/// runtime so a test on any host can build it with the mock runtime.
pub fn builder<R: Runtime>(builder: Builder<R>) -> Builder<R> {
    builder
        .manage(ShellKind::Mobile)
        .invoke_handler(generate_handler![info::shell_info])
}

/// Builds and runs the mobile app.
#[cfg(mobile)]
pub fn run() {
    builder(Builder::default())
        .run(tauri::generate_context!())
        .expect("error while running the Hulahoop app");
}

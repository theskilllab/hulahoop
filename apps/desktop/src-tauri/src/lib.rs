//! The Hulahoop app shell, shared by every target. A desktop build owns the
//! local server, the menu, the tray and the updater; a mobile build only signs
//! in to a server, so it carries none of them.

#[cfg(desktop)]
mod desktop;
#[cfg(desktop)]
mod dock;
mod info;
#[cfg(desktop)]
mod menu;
pub mod mobile;
#[cfg(desktop)]
mod server;
#[cfg(desktop)]
mod sound;
#[cfg(desktop)]
mod tray;
#[cfg(desktop)]
mod update;
#[cfg(desktop)]
mod window;

/// The one entry point: `main` calls it on a desktop, and Tauri's mobile
/// targets call it through the generated entry point.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(desktop)]
    desktop::run();
    #[cfg(mobile)]
    mobile::run();
}

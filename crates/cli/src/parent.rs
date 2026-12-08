//! `HULAHOOP_EXIT_WITH_PARENT`: the desktop app's `serve` and `runner` end
//! when the app is gone.
//!
//! macOS does not end a child with its parent, so after a force-quit both kept
//! running, and the next launch added a second runner beside them. The value
//! is the app's PID rather than a flag: a `hulahoop serve` started further
//! down, by a script that inherited the variable, has another parent and is
//! not affected.

use std::os::unix::process as unix_process;
use std::time::Duration;
use std::{env, process, thread};

const VARIABLE: &str = "HULAHOOP_EXIT_WITH_PARENT";
const CHECK_EVERY: Duration = Duration::from_secs(1);

/// Exits this process once its parent is gone, when `HULAHOOP_EXIT_WITH_PARENT`
/// names that parent now. Does nothing otherwise.
pub fn exit_with_parent() {
    let Some(parent) = env::var(VARIABLE)
        .ok()
        .and_then(|value| value.trim().parse::<u32>().ok())
    else {
        return;
    };
    if parent != unix_process::parent_id() {
        return;
    }
    thread::spawn(move || loop {
        thread::sleep(CHECK_EVERY);
        // An orphan is adopted by another process, so its parent PID changes.
        if unix_process::parent_id() != parent {
            process::exit(0);
        }
    });
}

//! What the page runs in. The page asks once at start and switches off every
//! call to a command the shell does not have.

use serde::Serialize;
use tauri::State;

/// Which shell the page runs in; each shell manages its own value.
#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum ShellKind {
    Desktop,
    Mobile,
}

/// The answer to `shell_info`.
#[derive(Serialize)]
pub struct ShellInfo {
    kind: ShellKind,
}

/// Reads the kind from managed state, so a test can build either shell on any host.
#[tauri::command]
pub fn shell_info(kind: State<'_, ShellKind>) -> ShellInfo {
    ShellInfo { kind: *kind }
}

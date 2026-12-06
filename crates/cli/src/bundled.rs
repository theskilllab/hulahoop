//! The tools a Linux release carries beside the binary. The tarball puts `jj`
//! in a `tools` directory next to `hulahoop`, and every command finds it by
//! putting that directory first on its own `PATH`. A nix build and the Mac
//! app have no such directory, so for them nothing changes.

use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::{env, iter};

#[cfg(test)]
mod tests;

/// Puts the `tools` directory beside the running executable first on `PATH`,
/// when there is one. Call it before anything reads `PATH` or starts a child.
pub fn put_tools_first() {
    let Ok(exe) = env::current_exe() else {
        return;
    };
    let Some(dir) = exe.parent() else {
        return;
    };
    let tools = dir.join("tools");
    if !tools.is_dir() {
        return;
    }
    let path = env::var_os("PATH").unwrap_or_default();
    if let Some(changed) = path_with(&tools, &path) {
        env::set_var("PATH", changed);
    }
}

/// `path` with `tools` as its first entry, or `None` when it already is.
pub fn path_with(tools: &Path, path: &OsStr) -> Option<OsString> {
    if env::split_paths(path).next().as_deref() == Some(tools) {
        return None;
    }
    let rest = env::split_paths(path).filter(|entry| !entry.as_os_str().is_empty());
    env::join_paths(iter::once(tools.to_path_buf()).chain(rest)).ok()
}

//! Which kind of install this binary is. The kind decides what
//! `hulahoop update` may do: nix and the app update themselves, a development
//! build has no release to compare, and only a release binary is replaced.

use crate::install::Layout;
use anyhow::{Context, Result};
use hulahoop_core::release as built;
use std::env;
use std::path::PathBuf;

/// The kinds of install, in the order they are recognised.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Built by nix from source; the flake input is what is updated.
    Nix,
    /// The server inside the Hulahoop app, which updates it.
    App,
    /// Built without a release number.
    Development,
    /// The binary `hulahoop install` put at the service's path on Linux.
    Service,
    /// A release binary anywhere else, such as an unpacked archive.
    Unpacked,
}

/// What the kind is decided from.
#[derive(Debug, Clone)]
pub struct Facts {
    /// The running binary, with links resolved.
    pub exe: PathBuf,
    /// Whether this is Linux, the only system with the service.
    pub linux: bool,
    /// The release this binary was built as, if any.
    pub version: Option<String>,
}

/// The kind of install `facts` describe. The nix wrapper execs a binary in
/// the store and an app bundle may carry a release number, so the places are
/// looked at before the number.
pub fn kind(facts: &Facts) -> Kind {
    if facts.exe.starts_with("/nix/store/") {
        return Kind::Nix;
    }
    if facts.exe.to_string_lossy().contains(".app/Contents/MacOS/") {
        return Kind::App;
    }
    if facts.version.is_none() {
        return Kind::Development;
    }
    if facts.linux && facts.exe == Layout::system().binary() {
        return Kind::Service;
    }
    Kind::Unpacked
}

/// The facts of the running binary.
pub fn look() -> Result<Facts> {
    let exe = env::current_exe().context("locating this executable")?;
    let exe = exe
        .canonicalize()
        .with_context(|| format!("resolving {}", exe.display()))?;
    Ok(Facts {
        exe,
        linux: cfg!(target_os = "linux"),
        version: built::version(),
    })
}

//! The service's files as `hulahoop update` replaces them: `sudo` asked for
//! up front, a backup of what runs now, the swap through the new release's
//! own `hulahoop install`, and the backup put back the same way.

use crate::install::{on_path, output_of, Layout};
use anyhow::{bail, Context, Result};
use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Why root is refused.
const ROOT: &str =
    "run hulahoop update as the person the service runs as, not as root; it asks for sudo itself";

/// The service `hulahoop install` made, and where its backup goes.
pub struct Service {
    layout: Layout,
    previous: PathBuf,
}

impl Service {
    /// The service at `layout`, its backup kept under `data_dir`.
    pub fn new(layout: Layout, data_dir: &Path) -> Service {
        Service {
            layout,
            previous: data_dir.join("install/previous"),
        }
    }

    /// The backup's directory: `hulahoop` and `tools/` as a release lays them
    /// out, so its `hulahoop install` installs it.
    pub fn previous(&self) -> &Path {
        &self.previous
    }

    /// Asks for `sudo` now, at the terminal, so the swap does not stop to ask
    /// while the queue is held.
    pub fn authorize(&self) -> Result<()> {
        if !on_path("sudo") {
            bail!("sudo is not on PATH; hulahoop update needs it to replace the service's files");
        }
        println!("sudo -v");
        let status = Command::new("sudo")
            .arg("-v")
            .status()
            .context("running sudo -v")?;
        if !status.success() {
            bail!("sudo -v failed; nothing was installed");
        }
        Ok(())
    }

    /// Keeps `sudo`'s cached password fresh while the update waits; a cache
    /// that has gone is asked for again by the swap itself.
    pub fn keep_authorized(&self) {
        let _ = Command::new("sudo")
            .args(["-n", "-v"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }

    /// Copies the installed binary and tools into `previous`, replacing an
    /// older backup. The files are world-readable, so no `sudo` is needed;
    /// `fs::copy` keeps each mode.
    pub fn back_up(&self) -> Result<()> {
        match fs::remove_dir_all(&self.previous) {
            Err(error) if error.kind() != ErrorKind::NotFound => {
                return Err(error).with_context(|| format!("removing {}", self.previous.display()));
            }
            _ => {}
        }
        let tools = self.previous.join("tools");
        fs::create_dir_all(&tools).with_context(|| format!("creating {}", tools.display()))?;
        copy(&self.layout.binary(), &self.previous.join("hulahoop"))?;
        for (from, name) in tool_files(&self.layout.tools())? {
            copy(&from, &tools.join(name))?;
        }
        Ok(())
    }

    /// Installs the release unpacked at `unpacked`; true when its
    /// `hulahoop install` exited 0.
    pub fn swap(&self, unpacked: &Path) -> bool {
        install(&unpacked.join("hulahoop"))
    }

    /// Installs the backup again; true when its `hulahoop install` exited 0.
    pub fn put_back(&self) -> bool {
        install(&self.previous.join("hulahoop"))
    }
}

/// Why this person may not update the service, or `None`.
pub fn refusal(root: bool) -> Option<&'static str> {
    root.then_some(ROOT)
}

/// Whether this process runs as root.
pub fn is_root() -> bool {
    output_of("id", &["-u"]).as_deref() == Some("0")
}

/// Runs `<binary> install` with this terminal and environment.
fn install(binary: &Path) -> bool {
    Command::new(binary)
        .arg("install")
        .status()
        .is_ok_and(|status| status.success())
}

fn copy(from: &Path, to: &Path) -> Result<()> {
    fs::copy(from, to)
        .map(|_| ())
        .with_context(|| format!("copying {} to {}", from.display(), to.display()))
}

/// The regular files in `dir` with their names; none when it is missing.
pub(super) fn tool_files(dir: &Path) -> Result<Vec<(PathBuf, OsString)>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).with_context(|| format!("reading {}", dir.display())),
    };
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry.with_context(|| format!("reading {}", dir.display()))?;
        if entry.file_type().is_ok_and(|kind| kind.is_file()) {
            files.push((entry.path(), entry.file_name()));
        }
    }
    Ok(files)
}

//! A binary run from an unpacked release, as `hulahoop update` replaces it:
//! the new `hulahoop` (and `tools/`) put beside the old under a temporary
//! name and renamed over it, the old kept as `.previous`, and the `up` that
//! runs it asked to restart.
//!
//! The running file is never written into: the new one arrives by rename, so
//! it is a new file. On arm64 macOS a write into a running, signed binary gets
//! the process killed.

use crate::restart;
use crate::update::say;
use crate::update::service::tool_files;
use anyhow::{bail, Context, Result};
use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// The binary's directory and what the last steps did in it.
pub struct Unpacked {
    /// The running binary, links resolved.
    binary: PathBuf,
    /// Its directory.
    dir: PathBuf,
    /// The data directory, where `up.pid` is.
    data_dir: PathBuf,
    /// The `up` `back_up` found running the binary.
    up: Option<u32>,
    /// Whether `swap` put a new `tools` in place.
    tools_swapped: bool,
    /// Whether the last `swap` or `put_back` asked `up` to restart.
    restarting: bool,
}

impl Unpacked {
    /// The binary at `binary`, its `up` found through `data_dir`.
    pub fn new(binary: PathBuf, data_dir: PathBuf) -> Unpacked {
        let dir = binary
            .parent()
            .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
        Unpacked {
            binary,
            dir,
            data_dir,
            up: None,
            tools_swapped: false,
            restarting: false,
        }
    }

    /// What must hold before anything is fetched: the directory can be
    /// written, and a live server (`server`, its process id) was started by
    /// an `up`, which alone restarts as the new binary.
    pub fn ready(&self, server: Option<i64>) -> Result<()> {
        if tempfile::tempfile_in(&self.dir).is_err() {
            bail!(say::not_writable(&self.dir.display().to_string()));
        }
        self.up_of(server)?;
        Ok(())
    }

    /// Puts the release unpacked at `release` beside the binary under
    /// temporary names and keeps the binary as `.previous`. Nothing is
    /// replaced; on an error the temporary names are removed.
    pub fn back_up(&mut self, release: &Path, server: Option<i64>) -> Result<()> {
        // The wait of `--wait` may have been long: `up` may have changed.
        self.up = self.up_of(server)?;
        self.tools_swapped = false;
        self.restarting = false;
        for name in [
            self.incoming(),
            self.previous(),
            self.tools_new(),
            self.tools_previous(),
        ] {
            remove(&name)?;
        }
        let placed = self.place(release);
        if placed.is_err() {
            let _ = remove(&self.incoming());
            let _ = remove(&self.tools_new());
        }
        placed
    }

    /// Renames the new files over the old and asks `up` to restart; true
    /// when every rename worked and a running `up` was asked.
    pub fn swap(&mut self) -> bool {
        let tools_new = self.tools_new();
        if tools_new.is_dir() {
            if self.tools().exists() && fs::rename(self.tools(), self.tools_previous()).is_err() {
                return false;
            }
            if fs::rename(&tools_new, self.tools()).is_err() {
                return false;
            }
            self.tools_swapped = true;
        }
        if fs::rename(self.incoming(), &self.binary).is_err() {
            return false;
        }
        self.restarting = self.up.is_some_and(restart::ask);
        self.up.is_none() || self.restarting
    }

    /// Whether the last `swap` or `put_back` asked `up` to restart.
    pub fn restarting(&self) -> bool {
        self.restarting
    }

    /// Renames the previous files back and, when `up` is still alive, asks it
    /// to restart onto them, whether or not `swap` had: restarting onto the
    /// old file is harmless. True when the files are back.
    pub fn put_back(&mut self) -> bool {
        let mut back = fs::rename(self.previous(), &self.binary).is_ok();
        if self.tools_swapped {
            back &= fs::remove_dir_all(self.tools()).is_ok();
        }
        if self.tools_previous().exists() {
            back &= fs::rename(self.tools_previous(), self.tools()).is_ok();
        }
        self.restarting = self
            .up
            .is_some_and(|up| restart::alive(up) && restart::ask(up));
        back
    }

    /// Where the old binary is kept.
    pub fn previous(&self) -> PathBuf {
        self.beside(".previous")
    }

    /// The `up` of the live server `server`; an error when a server is live
    /// that no `up` started.
    fn up_of(&self, server: Option<i64>) -> Result<Option<u32>> {
        let Some(server) = server else {
            return Ok(None);
        };
        match restart::up_of(&self.data_dir, server) {
            Some(up) => Ok(Some(up)),
            None => bail!(say::NOT_UP),
        }
    }

    /// Copies the release's files to the temporary names and links the
    /// binary to `.previous`.
    fn place(&self, release: &Path) -> Result<()> {
        copy(&release.join("hulahoop"), &self.incoming())?;
        let tools = release.join("tools");
        if tools.is_dir() {
            let tools_new = self.tools_new();
            fs::create_dir(&tools_new)
                .with_context(|| format!("creating {}", tools_new.display()))?;
            for (from, name) in tool_files(&tools)? {
                copy(&from, &tools_new.join(name))?;
            }
        }
        let previous = self.previous();
        if fs::hard_link(&self.binary, &previous).is_err() {
            copy(&self.binary, &previous)?;
        }
        Ok(())
    }

    /// The binary's name with `suffix`, in its directory.
    fn beside(&self, suffix: &str) -> PathBuf {
        let mut name = self
            .binary
            .file_name()
            .map_or_else(|| OsString::from("hulahoop"), OsString::from);
        name.push(suffix);
        self.dir.join(name)
    }

    fn incoming(&self) -> PathBuf {
        self.beside(".new")
    }

    fn tools(&self) -> PathBuf {
        self.dir.join("tools")
    }

    fn tools_new(&self) -> PathBuf {
        self.dir.join("tools.new")
    }

    fn tools_previous(&self) -> PathBuf {
        self.dir.join("tools.previous")
    }
}

/// Removes a file or a directory; nothing to do when it is missing.
fn remove(path: &Path) -> Result<()> {
    let removed = if path.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    };
    match removed {
        Err(error) if error.kind() != ErrorKind::NotFound => {
            Err(error).with_context(|| format!("removing {}", path.display()))
        }
        _ => Ok(()),
    }
}

fn copy(from: &Path, to: &Path) -> Result<()> {
    fs::copy(from, to)
        .map(|_| ())
        .with_context(|| format!("copying {} to {}", from.display(), to.display()))
}

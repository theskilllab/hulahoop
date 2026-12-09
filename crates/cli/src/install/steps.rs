//! What an install wants, and the elevated steps that get the machine there.
//! `steps` only reads the file system, so a test can point the layout at a
//! temporary directory and see exactly what would run.

use super::unit::{self, Recorded, UNIT_NAME};
use crate::prerequisites::Answers;
use anyhow::{Context, Result};
use std::collections::HashSet;
use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::{env, fs};

/// Where an install puts its files.
#[derive(Debug, Clone)]
pub struct Layout {
    /// `/usr/local`: the binary, its tools and the link on PATH go under it.
    pub prefix: PathBuf,
    /// `/etc/systemd/system`: where the unit goes.
    pub unit_dir: PathBuf,
}

impl Layout {
    /// The places a real install uses.
    pub fn system() -> Layout {
        Layout {
            prefix: PathBuf::from("/usr/local"),
            unit_dir: PathBuf::from("/etc/systemd/system"),
        }
    }

    /// The installed binary, which the service runs.
    pub fn binary(&self) -> PathBuf {
        self.prefix.join("lib/hulahoop/hulahoop")
    }

    /// The installed tools directory, beside the binary.
    pub fn tools(&self) -> PathBuf {
        self.prefix.join("lib/hulahoop/tools")
    }

    /// The link that puts `hulahoop` on every PATH.
    pub fn link(&self) -> PathBuf {
        self.prefix.join("bin/hulahoop")
    }

    /// The installed unit.
    pub fn unit(&self) -> PathBuf {
        self.unit_dir.join(UNIT_NAME)
    }
}

/// The flags of `hulahoop install`.
#[derive(Debug, Default, Clone)]
pub struct Flags {
    /// `--listen`: the address to listen on.
    pub listen: Option<String>,
    /// `--port`: the port to listen on.
    pub port: Option<u16>,
    /// `--refresh-path`: record this shell's PATH again.
    pub refresh_path: bool,
    /// `--install-packages`, `--sandbox` and `--prerequisites-by-hand`.
    pub answers: Answers,
}

/// Whose service this is and where its data lives.
#[derive(Debug, Clone)]
pub struct Who {
    /// The user the service runs as.
    pub user: String,
    /// That user's home directory.
    pub home: PathBuf,
    /// The data directory the service is given.
    pub data_dir: PathBuf,
}

/// Everything the unit says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    /// The user the service runs as.
    pub user: String,
    /// That user's home directory.
    pub home: PathBuf,
    /// The data directory the service is given.
    pub data_dir: PathBuf,
    /// The address the server listens on.
    pub listen: String,
    /// The server's port.
    pub port: u16,
    /// The PATH the service runs with.
    pub path: String,
}

impl Wanted {
    /// A flag wins, then what the installed unit records, then the default.
    /// The shell's PATH is taken when asked to or when nothing is installed.
    pub fn resolve(
        who: Who,
        flags: &Flags,
        recorded: Option<Recorded>,
        shell_path: String,
    ) -> Wanted {
        let installed = recorded.is_some();
        let recorded = recorded.unwrap_or_default();
        let path = match recorded.path {
            Some(path) if installed && !flags.refresh_path => path,
            _ => shell_path,
        };
        Wanted {
            user: who.user,
            home: who.home,
            data_dir: who.data_dir,
            listen: flags
                .listen
                .clone()
                .or(recorded.listen)
                .unwrap_or_else(|| "127.0.0.1".to_string()),
            port: flags.port.or(recorded.port).unwrap_or(9000),
            path,
        }
    }

    /// Where the unit is written as the user, before it is installed.
    pub fn staged_unit(&self) -> PathBuf {
        self.data_dir.join("install").join(UNIT_NAME)
    }
}

/// A shell's PATH as the service gets it: absolute entries only, each once,
/// without `skip` (the tools directory this binary put in front itself).
pub fn clean_path(path: &OsStr, skip: &Path) -> String {
    let mut seen = HashSet::new();
    env::split_paths(path)
        .filter(|entry| entry.is_absolute() && entry != skip)
        .filter(|entry| seen.insert(entry.clone()))
        .map(|entry| entry.to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join(":")
}

/// What systemd says of the service now.
#[derive(Debug, Clone, Copy)]
pub struct ServiceState {
    /// `systemctl is-enabled` says `enabled`.
    pub enabled: bool,
    /// `systemctl is-active` says `active`.
    pub active: bool,
}

/// One command run as root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Copies a file into place with a mode.
    Copy {
        from: PathBuf,
        to: PathBuf,
        mode: u32,
    },
    /// Points the link on PATH at the installed binary.
    Link { target: PathBuf, link: PathBuf },
    /// Systemd reads the unit again.
    DaemonReload,
    /// The service starts at boot.
    Enable,
    /// The running service picks up a new binary or unit.
    Restart,
    /// The service starts now.
    Start,
}

impl Step {
    /// The command, without the `sudo` in front.
    pub fn argv(&self) -> Vec<String> {
        let text = |path: &Path| path.to_string_lossy().to_string();
        let systemctl = |verb: &str| vec!["systemctl".into(), verb.into(), UNIT_NAME.into()];
        match self {
            Step::Copy { from, to, mode } => vec![
                "install".into(),
                "-D".into(),
                "-m".into(),
                format!("{mode:04o}"),
                text(from),
                text(to),
            ],
            Step::Link { target, link } => {
                vec!["ln".into(), "-sfn".into(), text(target), text(link)]
            }
            Step::DaemonReload => vec!["systemctl".into(), "daemon-reload".into()],
            Step::Enable => systemctl("enable"),
            Step::Restart => systemctl("restart"),
            Step::Start => systemctl("start"),
        }
    }
}

/// The steps that bring the machine to `wanted`, in the order they must run.
/// The unit is compared with what `unit::render` gives; it is copied from
/// `wanted.staged_unit()`, which the caller writes first.
pub fn steps(
    wanted: &Wanted,
    layout: &Layout,
    exe: &Path,
    service: ServiceState,
) -> Result<Vec<Step>> {
    let mut steps = Vec::new();
    let binary_changed = !same_bytes(exe, &layout.binary());
    if binary_changed {
        steps.push(copy(exe, &layout.binary(), 0o755));
    }
    let tools = tool_steps(exe, layout)?;
    let tools_changed = !tools.is_empty();
    steps.extend(tools);
    if fs::read_link(layout.link()).ok() != Some(layout.binary()) {
        steps.push(Step::Link {
            target: layout.binary(),
            link: layout.link(),
        });
    }
    let unit_changed = fs::read_to_string(layout.unit()).ok() != Some(unit::render(wanted, layout));
    if unit_changed {
        steps.push(copy(&wanted.staged_unit(), &layout.unit(), 0o644));
        steps.push(Step::DaemonReload);
    }
    if !service.enabled {
        steps.push(Step::Enable);
    }
    if !service.active {
        steps.push(Step::Start);
    } else if binary_changed || tools_changed || unit_changed {
        steps.push(Step::Restart);
    }
    Ok(steps)
}

/// A copy for each file in the `tools` directory beside `exe` that is missing
/// from the installed one or differs from it.
fn tool_steps(exe: &Path, layout: &Layout) -> Result<Vec<Step>> {
    let Some(source) = exe.parent().map(|dir| dir.join("tools")) else {
        return Ok(Vec::new());
    };
    if !source.is_dir() {
        return Ok(Vec::new());
    }
    let mut files = Vec::new();
    for entry in fs::read_dir(&source).with_context(|| format!("reading {}", source.display()))? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            files.push(entry);
        }
    }
    files.sort_by_key(|entry| entry.file_name());
    let mut steps = Vec::new();
    for entry in files {
        let to = layout.tools().join(entry.file_name());
        if same_bytes(&entry.path(), &to) {
            continue;
        }
        let executable = entry.metadata()?.permissions().mode() & 0o111 != 0;
        steps.push(copy(
            &entry.path(),
            &to,
            if executable { 0o755 } else { 0o644 },
        ));
    }
    Ok(steps)
}

fn copy(from: &Path, to: &Path, mode: u32) -> Step {
    Step::Copy {
        from: from.to_path_buf(),
        to: to.to_path_buf(),
        mode,
    }
}

fn same_bytes(a: &Path, b: &Path) -> bool {
    match (fs::read(a), fs::read(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

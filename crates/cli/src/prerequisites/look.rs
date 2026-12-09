//! Looks at the real machine. Every place it reads is an argument, so a test
//! can point it at a temporary directory.

use super::explain::PROFILE_NAME;
use super::{Found, Sandbox};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The kernel setting with which Ubuntu 23.10 and later refuse the user
/// namespaces bubblewrap needs.
const USERNS_SETTING: &str = "/proc/sys/kernel/apparmor_restrict_unprivileged_userns";

/// The variable the runner takes bubblewrap's path or name from.
const BWRAP_VAR: &str = "HULAHOOP_BWRAP";

/// Where `look` reads.
#[derive(Debug, Clone)]
pub struct Places {
    /// The service's PATH.
    pub path: String,
    /// `HULAHOOP_BWRAP` from the install's environment.
    pub bwrap_env: Option<String>,
    /// The service's environment file, `~/.config/hulahoop/service.env`.
    pub service_env: PathBuf,
    /// `/etc/apparmor.d`.
    pub apparmor_dir: PathBuf,
    /// The text of the user-namespace setting, empty when the kernel has none.
    pub setting: String,
}

impl Places {
    /// This machine, for a service that runs with `path` as its PATH and
    /// reads its environment file from under `home`.
    pub fn system(path: String, home: &Path) -> Places {
        Places {
            path,
            bwrap_env: env::var(BWRAP_VAR).ok(),
            service_env: home.join(".config/hulahoop/service.env"),
            apparmor_dir: PathBuf::from("/etc/apparmor.d"),
            setting: fs::read_to_string(USERNS_SETTING).unwrap_or_default(),
        }
    }
}

/// What the machine has.
pub fn look(places: &Places) -> Found {
    let bwrap = bwrap(places);
    let sandbox = match &bwrap {
        None => Sandbox::Unchecked,
        Some(program) => probe(program, &places.setting),
    };
    let narrow = narrow(places, bwrap.as_deref());
    Found {
        git: find(&places.path, "git").is_some(),
        bwrap,
        sandbox,
        apt: find(&places.path, "apt-get").is_some(),
        sudo: find(&places.path, "sudo").is_some(),
        narrow,
    }
}

/// `apparmor_parser`, which is often outside a person's PATH.
pub fn apparmor_parser(path: &str) -> Option<PathBuf> {
    find(&format!("{path}:/usr/sbin:/sbin"), "apparmor_parser")
}

/// The real path of the bubblewrap the runner will run: `HULAHOOP_BWRAP`
/// from the install's environment, then from the service's file, then
/// `bwrap`; a value with a `/` is a path, any other a name on the PATH.
fn bwrap(places: &Places) -> Option<PathBuf> {
    let named = places
        .bwrap_env
        .clone()
        .or_else(|| from_service_env(&places.service_env))
        .unwrap_or_else(|| "bwrap".to_string());
    let program = if named.contains('/') {
        PathBuf::from(named)
    } else {
        find(&places.path, &named)?
    };
    fs::canonicalize(program).ok()
}

/// The last `HULAHOOP_BWRAP=` line of a systemd environment file.
fn from_service_env(file: &Path) -> Option<String> {
    let text = fs::read_to_string(file).ok()?;
    text.lines()
        .filter_map(|line| line.trim().strip_prefix("HULAHOOP_BWRAP="))
        .map(|value| value.trim().trim_matches('"').to_string())
        .rfind(|value| !value.is_empty())
}

/// The same probe the runner checks the sandbox with.
fn probe(bwrap: &Path, setting: &str) -> Sandbox {
    let output = Command::new(bwrap)
        .args(["--ro-bind", "/", "/", "--unshare-pid", "true"])
        .output();
    let error = match output {
        Ok(output) if output.status.success() => return Sandbox::Starts,
        Ok(output) => String::from_utf8_lossy(&output.stderr).trim().to_string(),
        Err(error) => error.to_string(),
    };
    Sandbox::Refused {
        error,
        restricted: setting.trim() == "1",
    }
}

/// Whether the AppArmor profile for `bwrap` can be written and loaded.
fn narrow(places: &Places, bwrap: Option<&Path>) -> Result<(), &'static str> {
    let bwrap = bwrap.ok_or("bubblewrap is not installed")?;
    if apparmor_parser(&places.path).is_none() {
        return Err("apparmor_parser is not installed");
    }
    if !places.apparmor_dir.is_dir() {
        return Err("there is no /etc/apparmor.d directory");
    }
    let text = bwrap.to_string_lossy();
    if !text
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._+-".contains(c))
    {
        return Err("the path to bwrap has characters a profile cannot name plainly");
    }
    if governed(&places.apparmor_dir, &text) {
        return Err("another AppArmor profile already names bubblewrap");
    }
    Ok(())
}

/// A profile other than ours already names `bwrap`.
fn governed(apparmor_dir: &Path, bwrap: &str) -> bool {
    let Ok(entries) = fs::read_dir(apparmor_dir) else {
        return false;
    };
    entries
        .flatten()
        .filter(|entry| entry.file_name() != PROFILE_NAME)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .any(|entry| fs::read_to_string(entry.path()).is_ok_and(|profile| profile.contains(bwrap)))
}

/// The first file called `name` on `path`.
fn find(path: &str, name: &str) -> Option<PathBuf> {
    env::split_paths(path)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

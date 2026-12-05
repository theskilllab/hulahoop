//! The folders no run may read, whoever recorded them: the home folder and
//! what holds it, Hulahoop's data, and the places credentials are kept.
//!
//! Nothing tells a credential folder from another, so the places are a fixed
//! list. It stops the obvious ones; a person's approval of each folder is the
//! real gate.

use crate::environment::{Machine, ToolFolder};
use anyhow::{anyhow, Error, Result};
use std::fs;
use std::path::{Path, PathBuf};

/// Where credentials are kept, relative to the home.
const CREDENTIAL_PLACES: [&str; 14] = [
    ".ssh",
    ".gnupg",
    ".aws",
    ".azure",
    ".kube",
    ".docker",
    ".config/gcloud",
    ".config/gh",
    ".password-store",
    ".local/share/keyrings",
    "Library/Keychains",
    ".pi",
    ".claude",
    ".codex",
];

/// Where homes are kept, for a machine whose home the runner does not know.
const USUAL_HOMES: [&str; 3] = ["/home", "/Users", "/root"];

/// A tool folder a run may read: canonical, with its PATH entries resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Accepted {
    pub folder: PathBuf,
    pub on_path: Vec<PathBuf>,
}

/// `folder` as a run may read it, or why no run may.
pub(super) fn check(folder: &ToolFolder, machine: &Machine) -> Result<Accepted> {
    let refuse = |reason: &str| refusal(&folder.path, reason);
    let path = fs::canonicalize(&folder.path)
        .ok()
        .filter(|path| path.is_dir())
        .ok_or_else(|| refuse("is not a folder on this machine"))?;
    if let Some(reason) = forbidden(&path, machine) {
        return Err(refuse(&reason));
    }
    let on_path = folder
        .on_path
        .iter()
        .map(|entry| {
            fs::canonicalize(path.join(entry))
                .ok()
                .filter(|inside| inside.is_dir() && inside.starts_with(&path))
                .ok_or_else(|| {
                    anyhow!(
                        "This repository records the tool folder `{}`, whose entry on PATH `{entry}` is not a folder inside it. Correct it in the repository's row.",
                        folder.path.display()
                    )
                })
        })
        .collect::<Result<_>>()?;
    Ok(Accepted {
        folder: path,
        on_path,
    })
}

fn refusal(path: &Path, reason: &str) -> Error {
    anyhow!(
        "This repository records the tool folder `{}`, which {reason}. Correct it in the repository's row.",
        path.display()
    )
}

/// Why no run may read the canonical `path`, if none may.
fn forbidden(path: &Path, machine: &Machine) -> Option<String> {
    let home = machine.home.map(resolved);
    let holds_home = match &home {
        Some(home) => home.starts_with(path),
        None => USUAL_HOMES
            .map(|root| resolved(Path::new(root)))
            .iter()
            .any(|root| overlaps(path, root)),
    };
    if holds_home {
        return Some("no run may read: it is the home folder or holds it".to_string());
    }
    if overlaps(path, &resolved(machine.data_dir)) {
        return Some("no run may read: it is Hulahoop's data or holds it".to_string());
    }
    let home = home?;
    CREDENTIAL_PLACES
        .iter()
        .find(|place| overlaps(path, &home.join(place)))
        .map(|place| format!("no run may read: credentials are kept in ~/{place}"))
}

/// Whether one of `a` and `b` is, or is inside, the other.
fn overlaps(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

/// `path` canonical when it can be, else as it is.
fn resolved(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

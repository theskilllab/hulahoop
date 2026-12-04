//! The name of the branch a task's pull request is opened from: made from the
//! task's key and title, unless an agent named one that follows a convention
//! its skills or the repository set.

use anyhow::{bail, Result};

/// A title is cut to about this many characters, at a word, so the name
/// stays readable in a list of branches.
const TITLE_MAX: usize = 50;
const NAME_MAX: usize = 100;

/// `hul-95-remove-the-repository-line`: the task's key and its title, in
/// lowercase, with everything but letters and digits turned into dashes.
pub fn default_name(key: &str, title: &str) -> String {
    let key = slug(key, usize::MAX);
    let title = slug(title, TITLE_MAX);
    match (key.is_empty(), title.is_empty()) {
        (_, true) => key,
        (true, false) => title,
        (false, false) => format!("{key}-{title}"),
    }
}

/// The words of `text` joined by dashes, stopping before the word that would
/// pass `max`. A first word longer than `max` is cut to it.
fn slug(text: &str, max: usize) -> String {
    let lower = text.to_ascii_lowercase();
    let words = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty());
    let mut out = String::new();
    for word in words {
        if out.is_empty() {
            out.extend(word.chars().take(max));
        } else if out.len() + 1 + word.len() <= max {
            out.push('-');
            out.push_str(word);
        } else {
            break;
        }
    }
    out
}

/// A name an agent chose, trimmed, or why it cannot be a branch. Stricter
/// than git: only what reads the same in a shell, a URL and a pull request.
pub fn chosen(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        bail!("a branch name needs characters");
    }
    if name.len() > NAME_MAX {
        bail!("a branch name has at most {NAME_MAX} characters");
    }
    let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/');
    if let Some(bad) = name.chars().find(|c| !allowed(*c)) {
        bail!("a branch name has letters, digits, `-`, `_`, `.` and `/`; `{bad}` is none of them");
    }
    if name.contains("..") || name.eq_ignore_ascii_case("head") {
        bail!("git does not take `{name}` as a branch name");
    }
    for part in name.split('/') {
        if part.is_empty() {
            bail!("a branch name neither starts nor ends with `/`, nor has two in a row");
        }
        if part.starts_with(['.', '-']) || part.ends_with('.') || part.ends_with(".lock") {
            bail!("git does not take `{part}` as a part of a branch name");
        }
    }
    Ok(name.to_string())
}

#[cfg(test)]
mod tests;

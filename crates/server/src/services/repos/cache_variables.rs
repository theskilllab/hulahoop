//! The form a cache variable's name must have. Each name becomes a folder of
//! the repository's cache on the runner, so it never holds a path.

use anyhow::{bail, Result};

/// The longest name, in bytes.
const NAME_LIMIT: usize = 64;
/// The most names a repository records.
const COUNT_LIMIT: usize = 16;

/// The names in `text`, one per line, as they are stored: trimmed, blank
/// lines and repeats dropped. An error names the first one of the wrong form.
pub(super) fn cleaned(text: &str) -> Result<String> {
    let mut names: Vec<&str> = Vec::new();
    for name in text.lines().map(str::trim).filter(|name| !name.is_empty()) {
        check(name)?;
        if !names.contains(&name) {
            names.push(name);
        }
    }
    if names.len() > COUNT_LIMIT {
        bail!("a repository records at most {COUNT_LIMIT} cache variables");
    }
    Ok(names.join("\n"))
}

fn check(name: &str) -> Result<()> {
    let mut characters = name.chars();
    let starts_well = characters.next().is_some_and(|c| c.is_ascii_uppercase());
    let rest_well = characters.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
    if !starts_well || !rest_well {
        bail!("the cache variable `{name}` is not of the form A-Z followed by A-Z, 0-9 or _");
    }
    if name.len() > NAME_LIMIT {
        bail!("the cache variable `{name}` is longer than {NAME_LIMIT} bytes");
    }
    if name.starts_with("HULAHOOP_") {
        bail!("the cache variable `{name}` is one of Hulahoop's own");
    }
    Ok(())
}

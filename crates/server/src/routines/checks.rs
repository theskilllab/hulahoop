//! What a routine's name and prompt must be. Pure: no database.

use anyhow::{bail, Result};

/// A name long enough to tell routines apart in a list, short enough for one.
const NAME_CHARACTERS: usize = 80;
/// Lumi reads the prompt on every run, so it is kept to a page.
const PROMPT_BYTES: usize = 4000;

/// The name as stored: trimmed, not blank, at most 80 characters.
pub fn checked_name(written: &str) -> Result<String> {
    let name = written.trim();
    if name.is_empty() {
        bail!("a routine needs a name");
    }
    if name.chars().count() > NAME_CHARACTERS {
        bail!("a routine's name is at most {NAME_CHARACTERS} characters");
    }
    Ok(name.into())
}

/// The prompt as stored: trimmed, not blank, at most 4000 bytes.
pub fn checked_prompt(written: &str) -> Result<String> {
    let prompt = written.trim();
    if prompt.is_empty() {
        bail!("a routine needs a prompt: what Lumi should do each time");
    }
    if prompt.len() > PROMPT_BYTES {
        bail!("a routine's prompt is at most {PROMPT_BYTES} bytes");
    }
    Ok(prompt.into())
}

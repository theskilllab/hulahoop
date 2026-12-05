//! A temporary way to give a repository its setup and format commands: read
//! from its justfile, the first time one of its runs starts.
//!
//! This module is the only place that knows `just` and its `setup` and `fmt`
//! recipes. It is deleted when the onboarding run (HUL-111) works the
//! commands out and records them itself; nothing else depends on what it
//! knows.

use super::Commands;
use std::collections::HashMap;

/// The file the fill reads its commands from.
const JUSTFILE: &str = "justfile";

/// The repository files the fill wants to see, by repository-relative path.
pub const FILL_FROM: [&str; 1] = [JUSTFILE];

/// The commands a repository gets from `files` (path to text; a file that is
/// not in the repository is left out): `just setup` and `just fmt` where its
/// justfile has those recipes, with the justfile as the file they depend on.
/// No justfile, or neither recipe: no commands.
pub fn commands_from(files: &HashMap<String, String>) -> Commands {
    let Some(justfile) = files.get(JUSTFILE) else {
        return Commands::default();
    };
    let command = |recipe: &str| {
        if has_recipe(justfile, recipe) {
            format!("just {recipe}")
        } else {
            String::new()
        }
    };
    let (setup, format) = (command("setup"), command("fmt"));
    let files = if setup.is_empty() && format.is_empty() {
        Vec::new()
    } else {
        vec![JUSTFILE.to_string()]
    };
    Commands {
        setup,
        format,
        files,
    }
}

/// Whether `justfile` has a recipe or an alias named `recipe`. A recipe line
/// starts at column 0, with an optional `@`, the name, then anywhere a `:`
/// that is not `:=` (which would make it a variable).
fn has_recipe(justfile: &str, recipe: &str) -> bool {
    justfile
        .lines()
        .any(|line| recipe_line(line, recipe) || alias_line(line, recipe))
}

fn recipe_line(line: &str, recipe: &str) -> bool {
    let line = line.strip_prefix('@').unwrap_or(line);
    let Some(rest) = line.strip_prefix(recipe) else {
        return false;
    };
    if rest.starts_with(is_name_char) {
        return false;
    }
    rest.match_indices(':')
        .any(|(at, _)| !rest[at + 1..].starts_with('='))
}

fn alias_line(line: &str, recipe: &str) -> bool {
    let Some(rest) = line.strip_prefix("alias") else {
        return false;
    };
    if !rest.starts_with(char::is_whitespace) {
        return false;
    }
    rest.trim_start().strip_prefix(recipe).is_some_and(|after| {
        !after.starts_with(is_name_char) && after.trim_start().starts_with(":=")
    })
}

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-'
}

#[cfg(test)]
mod tests;

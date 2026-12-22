//! The files the check reads.

use std::fs;
use std::io;
use std::path::Path;

/// Where the walk starts, relative to the root. A start that does not exist is
/// skipped, so a scratch tree needs only `crates`.
const STARTS: [&str; 2] = ["crates", "apps/desktop/src-tauri"];

/// Directory names never read: build output, generated code and tests.
const SKIPPED_NAMES: [&str; 3] = ["target", "gen", "tests"];

/// The entity crate's sources, which `just entity` generates.
const GENERATED: &str = "crates/entity/src";

/// The source files to check under `root`, as paths relative to it, with `/`, sorted.
pub fn source_files(root: &Path) -> io::Result<Vec<String>> {
    let mut files = Vec::new();
    for start in STARTS {
        if root.join(start).is_dir() {
            walk(root, start, &mut files)?;
        }
    }
    files.sort();
    Ok(files)
}

/// Adds the `.rs` files under `dir` (relative to `root`) to `files`, without
/// following symlinked directories.
fn walk(root: &Path, dir: &str, files: &mut Vec<String>) -> io::Result<()> {
    for entry in fs::read_dir(root.join(dir))? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let path = format!("{dir}/{name}");
        let kind = entry.file_type()?;
        if kind.is_dir() {
            if !SKIPPED_NAMES.contains(&name) && path != GENERATED {
                walk(root, &path, files)?;
            }
        } else if kind.is_file() && name.ends_with(".rs") {
            files.push(path);
        }
    }
    Ok(())
}

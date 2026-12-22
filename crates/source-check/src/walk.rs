//! The files the check reads.

use std::io;
use std::path::Path;

/// The source files to check under `root`, as paths relative to it, with `/`, sorted.
pub fn source_files(root: &Path) -> io::Result<Vec<String>> {
    let _ = root;
    todo!()
}

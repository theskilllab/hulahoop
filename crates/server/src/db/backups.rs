//! Bounding the disk the backup copies take.

use std::fs;
use std::path::{Path, PathBuf};

/// A copy this large holds the run events from before they moved out of the
/// database; the copies taken since are a fraction of it.
const LARGE_BYTES: u64 = 256 * 1024 * 1024;

/// How many of the newest copies are kept whatever their size.
const NEWEST_KEPT: usize = 3;

/// Removes every copy over [`LARGE_BYTES`] that is not among the newest
/// [`NEWEST_KEPT`], with its `-wal` and `-shm`, so at most three large copies
/// are ever kept and they leave over the next upgrades.
pub(super) fn prune_large(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut copies: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "sqlite"))
        .collect();
    copies.sort();
    let older = copies.len().saturating_sub(NEWEST_KEPT);
    for copy in &copies[..older] {
        let large = fs::metadata(copy).is_ok_and(|meta| meta.len() > LARGE_BYTES);
        if !large {
            continue;
        }
        let _ = fs::remove_file(copy);
        for suffix in ["-wal", "-shm"] {
            let _ = fs::remove_file(PathBuf::from(format!("{}{suffix}", copy.display())));
        }
    }
}

//! A zip file read in place: its list of files, or one file inside it.
//! Nothing is extracted to disk, and the archive's own sizes are trusted
//! only to refuse early.

use super::read::{bounded, over_limit, unread, unreadable, Content};
use crate::lumi::task_files::{is_text, COPY_LIMIT_BYTES};
use ::zip::ZipArchive;
use anyhow::{bail, Result};
use serde_json::{json, Value};
use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::path::Path;

/// The most entries one listing gives; the rest are counted.
pub(super) const LISTED_ENTRIES: usize = 500;

/// Whether a stored file is a zip, by its mime type or its name.
pub(super) fn is_zip(mime: &str, filename: &str) -> bool {
    matches!(mime, "application/zip" | "application/x-zip-compressed")
        || filename.to_ascii_lowercase().ends_with(".zip")
}

/// The listing of the zip at `path`.
pub(super) fn listing_at(path: &Path) -> Value {
    match File::open(path) {
        Ok(file) => listing(BufReader::new(file)),
        Err(_) => could_not_be_read(),
    }
}

/// One entry of the zip at `path`, named `filename` in refusals.
pub(super) fn entry_at(path: &Path, filename: &str, entry: &str) -> Result<Content> {
    match File::open(path) {
        Ok(file) => entry_text(BufReader::new(file), filename, entry),
        Err(_) => Ok(unreadable()),
    }
}

/// The files in an archive, in its order, without directories. Sizes are
/// uncompressed.
pub(super) fn listing(reader: impl Read + Seek) -> Value {
    let Ok(mut archive) = ZipArchive::new(reader) else {
        return could_not_be_read();
    };
    let (mut entries, mut left_out) = (Vec::new(), 0);
    for index in 0..archive.len() {
        let Ok(file) = archive.by_index_raw(index) else {
            return could_not_be_read();
        };
        if file.is_dir() {
            continue;
        }
        if entries.len() == LISTED_ENTRIES {
            left_out += 1;
            continue;
        }
        let Ok(name) = file.name() else {
            return could_not_be_read();
        };
        entries.push(json!({ "path": name, "size": file.size() }));
    }
    json!({ "entries": entries, "entries_left_out": left_out })
}

/// The text of the entry named exactly `entry`. An entry has no mime type,
/// so its name decides whether it is text.
pub(super) fn entry_text(reader: impl Read + Seek, filename: &str, entry: &str) -> Result<Content> {
    let Ok(mut archive) = ZipArchive::new(reader) else {
        return Ok(unreadable());
    };
    let Some(index) = archive.index_for_name(entry) else {
        bail!("no such entry in {filename}: {entry}");
    };
    let Ok(file) = archive.by_index(index) else {
        return Ok(unreadable());
    };
    if file.is_dir() {
        bail!("no such entry in {filename}: {entry}");
    }
    if !is_text("", entry) {
        let name = entry.rsplit('/').next().unwrap_or(entry);
        return Ok(Content::Unread(format!("not text ({name})")));
    }
    if file.size() > COPY_LIMIT_BYTES {
        return Ok(over_limit(&format!("{} bytes", file.size())));
    }
    Ok(bounded(file))
}

fn could_not_be_read() -> Value {
    unread("could not be read".into())
}

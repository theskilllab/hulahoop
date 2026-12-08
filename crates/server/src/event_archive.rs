//! The file a finished run's events are kept in once they leave the database:
//! `events.jsonl.gz` in the run's folder, one JSON object per event in `seq`
//! order, gzip-compressed so a person can still read it with `zcat`. The same
//! pass compresses the run's `agent.jsonl`. No SQL here; the move itself is
//! in `engine/event_archive.rs`.

use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::{fs, io};
use uuid::Uuid;

/// The archive's name inside a run's folder.
pub const FILE: &str = "events.jsonl.gz";

/// The log the runner writes, and its compressed form.
pub const LOG: &str = "agent.jsonl";
pub const LOG_GZ: &str = "agent.jsonl.gz";

/// One event as the table stores it. `payload` and `created_at` are kept as
/// the stored text, so what is read back is byte-identical to the column.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, FromRow)]
pub struct StoredEvent {
    pub id: Uuid,
    pub seq: i64,
    pub kind: String,
    pub payload: String,
    pub created_at: String,
}

/// Writes an archive through a `.tmp` file, renamed into place only once it
/// is complete and on disk, so a crash never leaves half an archive behind
/// under the real name.
pub struct Writer {
    encoder: GzEncoder<BufWriter<File>>,
    tmp: PathBuf,
    target: PathBuf,
}

impl Writer {
    /// Starts the archive of the run whose folder is `dir`.
    pub fn create(dir: &Path) -> io::Result<Self> {
        let target = dir.join(FILE);
        let tmp = dir.join(format!("{FILE}.tmp"));
        let file = File::create(&tmp)?;
        Ok(Self {
            encoder: GzEncoder::new(BufWriter::new(file), Compression::default()),
            tmp,
            target,
        })
    }

    /// Appends events, which come in `seq` order.
    pub fn write(&mut self, events: &[StoredEvent]) -> io::Result<()> {
        for event in events {
            serde_json::to_writer(&mut self.encoder, event)?;
            self.encoder.write_all(b"\n")?;
        }
        Ok(())
    }

    /// Completes the file, syncs it and gives it its real name.
    pub fn finish(self) -> io::Result<()> {
        let file = self
            .encoder
            .finish()?
            .into_inner()
            .map_err(|e| e.into_error())?;
        file.sync_all()?;
        fs::rename(&self.tmp, &self.target)
    }
}

/// The events archived in `dir`, in `seq` order. A missing file is no events:
/// the transcript then falls back to the run's log.
pub fn read(dir: &Path) -> io::Result<Vec<StoredEvent>> {
    let file = match File::open(dir.join(FILE)) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut events = Vec::new();
    for line in BufReader::new(GzDecoder::new(file)).lines() {
        events.push(serde_json::from_str(&line?)?);
    }
    Ok(events)
}

/// Replaces `agent.jsonl` with `agent.jsonl.gz`. It is the bulk of a run's
/// folder and only read when someone opens the run. Nothing to do when there
/// is no plain log.
pub fn compress_log(dir: &Path) -> io::Result<()> {
    let plain = dir.join(LOG);
    let mut source = match File::open(&plain) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let tmp = dir.join(format!("{LOG_GZ}.tmp"));
    let mut encoder = GzEncoder::new(BufWriter::new(File::create(&tmp)?), Compression::default());
    io::copy(&mut source, &mut encoder)?;
    let file = encoder.finish()?.into_inner().map_err(|e| e.into_error())?;
    file.sync_all()?;
    fs::rename(&tmp, dir.join(LOG_GZ))?;
    fs::remove_file(plain)
}

/// A run's log as text: `agent.jsonl` when it is there, else its compressed
/// form, else nothing.
pub fn read_log(dir: &Path) -> io::Result<String> {
    match fs::read_to_string(dir.join(LOG)) {
        Ok(text) => return Ok(text),
        Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
        Err(_) => {}
    }
    let file = match File::open(dir.join(LOG_GZ)) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(String::new()),
        Err(error) => return Err(error),
    };
    let mut text = String::new();
    GzDecoder::new(file).read_to_string(&mut text)?;
    Ok(text)
}

#[cfg(test)]
mod tests;

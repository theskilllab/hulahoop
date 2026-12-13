//! What `read_artifact` reads, and the piece of text one call gives back.

use super::{no_such, parsed, zip, Reach};
use crate::engine::Engine;
use crate::lumi::task_files::{is_text, COPY_LIMIT_BYTES};
use crate::mcp::tools::Args;
use crate::mcp::Touched;
use crate::model::{Artifact, ArtifactFile};
use crate::services::ArtifactService;
use anyhow::{bail, Result};
use serde_json::{json, Map, Value};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use tokio::task;
use uuid::Uuid;

/// The most text one call returns, in bytes.
pub(super) const PIECE_BYTES: usize = 64 * 1024;

/// What a file gave: its text, or why it gives none.
#[derive(Debug)]
pub(super) enum Content {
    Text(String),
    Unread(String),
}

pub(super) async fn read(
    engine: &Engine,
    user: Uuid,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    let artifact = reachable(engine, user, args.given("artifact"), touched).await?;
    let offset = offset(args)?;
    let head = json!({ "artifact": artifact.id, "title": artifact.title });
    let files = ArtifactService::new(&engine.db).files(artifact.id).await?;
    let entry = args.text("entry");
    let file = match args.text("file") {
        Some(given) => files
            .iter()
            .find(|file| parsed(given) == Some(file.id))
            .ok_or_else(|| no_such("file in this artifact", given))?,
        None if entry.is_none() && !artifact.content.is_empty() => {
            let result = joined(head, window(&artifact.content, offset)?);
            return Ok(noted(result, artifact.id, touched));
        }
        None => only_file(&files)?,
    };
    let head = joined(
        head,
        json!({ "file": file.id, "filename": file.filename,
                "mime": file.mime, "size": file.size }),
    );
    let path = ArtifactService::new(&engine.db).file_path(file);
    let result = joined(head, from_file(path, file, entry, offset).await?);
    Ok(noted(result, artifact.id, touched))
}

/// `result`, after noting `artifact` as read when the call gave its text or a
/// zip's file list. An `unread` answer read nothing a source could name.
fn noted(result: Value, artifact: Uuid, touched: &mut Touched) -> Value {
    if result.get("text").is_some() || result.get("entries").is_some() {
        touched.artifact = Some(artifact);
    }
    result
}

/// The artifact named, when the caller is a member of its workspace.
async fn reachable(
    engine: &Engine,
    user: Uuid,
    given: &str,
    touched: &mut Touched,
) -> Result<Artifact> {
    let refusal = || no_such("artifact", given);
    let found = match parsed(given) {
        Some(id) => ArtifactService::new(&engine.db).find(id).await?,
        None => None,
    };
    let artifact = found.ok_or_else(refusal)?;
    Reach::new(engine, user, None)
        .check(artifact.workspace_id, touched, refusal)
        .await?;
    Ok(artifact)
}

fn offset(args: &Args) -> Result<usize> {
    let offset = args.number("offset").unwrap_or(0);
    usize::try_from(offset).or_else(|_| bail!("offset cannot be negative"))
}

/// The file to read when the call names none: the artifact's only one.
fn only_file(files: &[ArtifactFile]) -> Result<&ArtifactFile> {
    match files {
        [file] => Ok(file),
        [] => bail!("this artifact holds nothing"),
        _ => bail!(
            "this artifact holds {} files; pass one as file",
            files.len()
        ),
    }
}

/// A file's listing when it is a zip read without `entry`; otherwise a
/// piece of its text, or of the entry's.
async fn from_file(
    path: PathBuf,
    file: &ArtifactFile,
    entry: Option<&str>,
    offset: usize,
) -> Result<Value> {
    let is_zip = zip::is_zip(&file.mime, &file.filename);
    let content = match entry {
        None if is_zip => return Ok(task::spawn_blocking(move || zip::listing_at(&path)).await?),
        Some(entry) if is_zip => {
            let (filename, entry) = (file.filename.clone(), entry.to_string());
            task::spawn_blocking(move || zip::entry_at(&path, &filename, &entry)).await??
        }
        Some(_) => bail!("{} is not a zip; leave entry out", file.filename),
        None => {
            let file = file.clone();
            task::spawn_blocking(move || plain(&path, &file)).await?
        }
    };
    match content {
        Content::Text(text) => window(&text, offset),
        Content::Unread(reason) => Ok(unread(reason)),
    }
}

/// A file outside any zip, by the type and size it was stored with first.
fn plain(path: &Path, file: &ArtifactFile) -> Content {
    if !is_text(&file.mime, &file.filename) {
        return Content::Unread(format!("not text ({})", file.mime));
    }
    if u64::try_from(file.size).unwrap_or(u64::MAX) > COPY_LIMIT_BYTES {
        return over_limit(&format!("{} bytes", file.size));
    }
    match File::open(path) {
        Ok(opened) => bounded(opened),
        Err(_) => unreadable(),
    }
}

/// At most the limit read from `reader`, as text. The declared size of what
/// is read is never trusted: a reader may give more than it said.
pub(super) fn bounded(reader: impl Read) -> Content {
    let mut bytes = Vec::new();
    if reader
        .take(COPY_LIMIT_BYTES + 1)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return unreadable();
    }
    if bytes.len() as u64 > COPY_LIMIT_BYTES {
        return over_limit(&format!("more than {COPY_LIMIT_BYTES} bytes"));
    }
    match String::from_utf8(bytes) {
        Ok(text) => Content::Text(text),
        Err(_) => Content::Unread("not valid UTF-8".into()),
    }
}

pub(super) fn over_limit(size: &str) -> Content {
    let limit_mib = COPY_LIMIT_BYTES / (1024 * 1024);
    Content::Unread(format!("over the {limit_mib} MB limit ({size})"))
}

pub(super) fn unreadable() -> Content {
    Content::Unread("could not be read".into())
}

pub(super) fn unread(reason: String) -> Value {
    json!({ "unread": reason })
}

/// The piece of `text` from byte `offset`: at most `PIECE_BYTES`, ending on
/// a character boundary, with where the next piece starts.
pub(super) fn window(text: &str, offset: usize) -> Result<Value> {
    let len = text.len();
    if offset > len {
        bail!("offset {offset} is past the end ({len} bytes)");
    }
    if !text.is_char_boundary(offset) {
        bail!("offset {offset} is inside a character");
    }
    let mut end = (offset + PIECE_BYTES).min(len);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    Ok(json!({
        "text": &text[offset..end],
        "offset": offset,
        "next_offset": (end < len).then_some(end),
        "remaining": len - end,
    }))
}

/// `head`'s fields followed by `rest`'s.
fn joined(head: Value, rest: Value) -> Value {
    let mut fields = Map::new();
    for part in [head, rest] {
        if let Value::Object(part) = part {
            fields.extend(part);
        }
    }
    Value::Object(fields)
}

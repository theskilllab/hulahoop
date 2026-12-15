//! The key a writing is stored under: the repository and the ticked tasks,
//! so the same tasks find the same text whatever the version or commit.

use sha2::{Digest, Sha256};
use uuid::Uuid;

/// `sha256(repo id + "\n" + the ticked task ids, sorted, one per line)`, hex.
pub(crate) fn input_key(repo: Uuid, tasks: &[Uuid]) -> String {
    let mut ids: Vec<String> = tasks.iter().map(Uuid::to_string).collect();
    ids.sort();
    let text = format!("{repo}\n{}", ids.join("\n"));
    hex::encode(Sha256::digest(text.as_bytes()))
}

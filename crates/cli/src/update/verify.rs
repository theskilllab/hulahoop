//! The signature of a release's `SHA256SUMS`, checked as the app's updater
//! checks its own: the key and the signature are each base64 of minisign's
//! text, signed by the same key.

use anyhow::{anyhow, bail, Result};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use minisign_verify::{PublicKey, Signature};

/// Checks that `signature`, the text of `SHA256SUMS.sig`, signs `sums` with
/// `key`, the update key built into this binary.
pub fn signed(sums: &[u8], signature: &str, key: &str) -> Result<()> {
    let key = decoded(key)
        .and_then(|text| PublicKey::decode(&text).ok())
        .ok_or_else(|| anyhow!("the update key in this build cannot be read"))?;
    let signature = decoded(signature)
        .and_then(|text| Signature::decode(&text).ok())
        .ok_or_else(|| anyhow!("SHA256SUMS.sig cannot be read as a signature"))?;
    if key.verify(sums, &signature, true).is_err() {
        bail!("the signature of SHA256SUMS does not match this build's update key");
    }
    Ok(())
}

/// The text `base64` wraps, if it is base64 of text.
fn decoded(base64: &str) -> Option<String> {
    let bytes = STANDARD.decode(base64.trim()).ok()?;
    String::from_utf8(bytes).ok()
}

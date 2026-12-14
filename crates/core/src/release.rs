//! The release this binary was built as and the key its updates are checked
//! against.

use std::env;

/// The release this binary was built as, without a leading `v`. None for a
/// development build, unless `HULAHOOP_DEV_VERSION` names one.
pub fn version() -> Option<String> {
    without_v(built_or(
        option_env!("HULAHOOP_VERSION"),
        env::var("HULAHOOP_DEV_VERSION").ok(),
    ))
}

/// The key an update's signature is checked against. None when none was
/// built in, unless `HULAHOOP_DEV_UPDATE_KEY` names one.
pub fn update_key() -> Option<String> {
    built_or(
        option_env!("HULAHOOP_UPDATER_PUBKEY"),
        env::var("HULAHOOP_DEV_UPDATE_KEY").ok(),
    )
}

/// Whether `latest` is a newer release than `installed`. None when either is
/// not two to four dot-separated numbers.
pub fn newer(latest: &str, installed: &str) -> Option<bool> {
    Some(numbers(latest)? > numbers(installed)?)
}

/// The value built into the binary when there is one, else the variable's;
/// a value that is empty once trimmed counts as none.
fn built_or(built: Option<&str>, variable: Option<String>) -> Option<String> {
    let present = |value: &str| {
        let value = value.trim();
        (!value.is_empty()).then(|| value.to_string())
    };
    built
        .and_then(present)
        .or_else(|| variable.as_deref().and_then(present))
}

/// A tag is `v0.4.0`; the release it names is `0.4.0`.
fn without_v(version: Option<String>) -> Option<String> {
    version.map(|value| value.strip_prefix('v').map(str::to_string).unwrap_or(value))
}

/// A release's four numbers, a missing one counting as zero so that `0.5`
/// equals `0.5.0`.
fn numbers(release: &str) -> Option<[u64; 4]> {
    let parts: Vec<&str> = release.split('.').collect();
    if !(2..=4).contains(&parts.len()) {
        return None;
    }
    let mut numbers = [0; 4];
    for (slot, part) in numbers.iter_mut().zip(parts) {
        if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        *slot = part.parse().ok()?;
    }
    Some(numbers)
}

#[cfg(test)]
mod tests;

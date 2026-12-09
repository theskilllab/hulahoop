//! Reading a report's `null` as a missing value.

use serde::{Deserialize, Deserializer};

/// Reads `null` in a defaulted field as its default, the same as a missing
/// key, so a runner that sends `null` for a value it does not have is not
/// refused.
pub(super) fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

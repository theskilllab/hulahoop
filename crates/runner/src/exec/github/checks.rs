//! Which check runs the check watch reports as failing.

use hulahoop_core::checks::is_failing_conclusion;
use serde_json::Value;

/// The names of the check runs whose conclusion is a failing one.
pub(super) fn failing_checks(runs: &[Value]) -> Vec<String> {
    runs.iter()
        .filter(|check| {
            check["conclusion"]
                .as_str()
                .is_some_and(is_failing_conclusion)
        })
        .filter_map(|check| check["name"].as_str().map(str::to_string))
        .collect()
}

#[cfg(test)]
mod tests;

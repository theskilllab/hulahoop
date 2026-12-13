//! Which check runs the check watch reports as failing.

use serde_json::Value;

/// The names of the check runs whose conclusion is a failing one.
pub(super) fn failing_checks(runs: &[Value]) -> Vec<String> {
    runs.iter()
        .filter(|check| {
            matches!(
                check["conclusion"].as_str(),
                Some("failure") | Some("timed_out") | Some("cancelled") | Some("action_required")
            )
        })
        .filter_map(|check| check["name"].as_str().map(str::to_string))
        .collect()
}

#[cfg(test)]
mod tests;

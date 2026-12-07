//! The title and description of a pull request, read from an `open_pr` job.

use serde_json::Value;

/// The title and description to send to GitHub: the server composed both, so
/// they go as they are. Without a title the branch name stands in.
pub(super) fn pull_request_text(pull: &Value, branch: &str) -> (String, String) {
    let title = pull["title"].as_str().unwrap_or(branch).to_string();
    let body = pull["body"].as_str().unwrap_or("").to_string();
    (title, body)
}

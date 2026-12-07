//! The runner sends the pull request's title and description the server
//! composed, untouched: no suffix, no heading, no footer.

use super::super::pull_text::pull_request_text;
use serde_json::json;

#[test]
fn the_title_and_description_are_sent_as_the_server_gave_them() {
    let pull = json!({
        "title": "fix(cart): keep the total in step",
        "body": "## Why\n\nThe total drifted.\n",
    });
    let (title, body) = pull_request_text(&pull, "fix/cart-total");
    assert_eq!(title, "fix(cart): keep the total in step");
    assert_eq!(body, "## Why\n\nThe total drifted.\n");
}

#[test]
fn with_no_title_the_branch_name_is_the_title() {
    let (title, body) = pull_request_text(&json!({}), "shp-1-cart-total");
    assert_eq!(title, "shp-1-cart-total");
    assert_eq!(body, "");
}

#[test]
fn nothing_names_hulahoop() {
    let given = json!({"title": "Keep the total", "body": "Kept it."});
    for pull in [given, json!({})] {
        let (title, body) = pull_request_text(&pull, "b");
        assert!(!title.contains("hulahoop"), "{title}");
        assert!(!body.contains("Opened by Hulahoop"), "{body}");
        assert!(!body.contains("What changed"), "{body}");
    }
}

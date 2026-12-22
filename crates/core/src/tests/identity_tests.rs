use super::*;

#[test]
fn a_name_becomes_a_slug_a_git_identity_can_hold() {
    assert_eq!(slugify("Architect"), "architect");
    assert_eq!(slugify("Test Author"), "test-author");
    assert_eq!(slugify("Ada Lovelace (plans)"), "ada-lovelace-plans");
    assert_eq!(slugify("  Review   Bot  "), "review-bot");
}

#[test]
fn the_commit_is_named_after_the_agent_not_a_role() {
    assert_eq!(
        commit_name(Some("hulahoop-dev"), Some("Test Author")),
        "hulahoop-dev-test-author"
    );
    assert_eq!(
        commit_email(Some("5834164"), Some("hulahoop-dev"), Some("Architect")),
        "5834164+hulahoop-dev-architect[bot]@users.noreply.github.com"
    );
}

#[test]
fn without_an_agent_name_the_app_stands_alone() {
    assert_eq!(commit_name(Some("hulahoop-dev"), None), "hulahoop-dev");
    assert_eq!(commit_name(None, Some("Architect")), "architect");
    assert_eq!(commit_name(None, None), "hulahoop");
    assert_eq!(
        commit_email(None, None, Some("Architect")),
        "hulahoop@hulahoop.invalid"
    );
    assert_eq!(
        commit_email(Some("5834164"), Some("hulahoop-dev"), None),
        "5834164+hulahoop-dev[bot]@users.noreply.github.com"
    );
}

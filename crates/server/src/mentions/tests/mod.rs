use super::*;

#[test]
fn candidates_run_longest_first_and_skip_emails() {
    let found = mention_candidates("ping @Test Author, and mail me@example.com or @lumi.");
    assert_eq!(
        found,
        vec![
            vec!["TestAuthor".to_string(), "Test".to_string()],
            vec!["lumi".to_string()],
        ]
    );
    assert!(mention_candidates("@ nobody").is_empty());
}

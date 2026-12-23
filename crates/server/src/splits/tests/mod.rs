use super::{and_list, note_line, order_sentence, Sibling};
use uuid::Uuid;

fn member(status: &str, settled: bool, pr_url: Option<&str>) -> Sibling {
    Sibling {
        id: Uuid::now_v7(),
        key: "SHP-2".into(),
        title: "Web".into(),
        status: status.into(),
        repo_name: Some("web".into()),
        merge_order: 1,
        pr_number: None,
        pr_url: pr_url.map(Into::into),
        settled,
    }
}

#[test]
fn lists_read_as_sentences() {
    let keys = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(and_list(&keys(&["a"])), "a");
    assert_eq!(and_list(&keys(&["a", "b", "c"])), "a, b and c");
    assert_eq!(
        order_sentence(&keys(&["SHP-2", "SHP-1"])),
        "Merge order: SHP-2, then SHP-1."
    );
}

#[test]
fn a_note_line_says_how_the_sibling_stands() {
    assert_eq!(
        note_line(&member("backlog", false, None), false),
        "SHP-2 · `web` · no pull request yet"
    );
    assert_eq!(
        note_line(&member("done", true, Some("https://x/pull/9")), false),
        "SHP-2 · `web` · https://x/pull/9 · merged"
    );
    assert_eq!(
        note_line(&member("cancelled", true, None), false),
        "SHP-2 · `web` · no pull request yet · cancelled"
    );
    let mut own = member("in_review", false, None);
    own.repo_name = None;
    assert_eq!(note_line(&own, true), "**This pull request**");
}

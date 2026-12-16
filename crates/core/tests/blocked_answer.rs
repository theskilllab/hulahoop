//! What an agent named in an answer is told about the question it is handed.

use hulahoop_core::runspec::named_in_answer_note;

#[test]
fn the_named_note_says_who_asked_and_who_follows() {
    assert_eq!(
        named_in_answer_note("Test Author"),
        "A person answered this question, which Test Author asked, and named you to take the next turn. Do what the answer asks of you; Test Author takes its turn after yours."
    );
}

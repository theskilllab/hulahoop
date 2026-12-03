use super::{items, ticked, Item};

fn item(number: usize, text: &str, done: bool) -> Item {
    Item {
        number,
        text: text.to_string(),
        done,
    }
}

#[test]
fn items_are_task_list_lines_numbered_in_order() {
    let document = "## Done when\n\n- [ ] The form is centred\n- [x] Tabs are gone\n  * [ ] nested one\n1. [X] numbered\n2) [ ] also numbered\n\nNot an item:\n- plain bullet\n- [] no space in the box\n-[ ] no space after the marker\n- [ ]\n";
    assert_eq!(
        items(document),
        [
            item(1, "The form is centred", false),
            item(2, "Tabs are gone", true),
            item(3, "nested one", false),
            item(4, "numbered", true),
            item(5, "also numbered", false),
        ]
    );
    assert!(items("no list here").is_empty());
}

#[test]
fn an_example_inside_a_code_block_is_not_an_item() {
    let document =
        "- [ ] real\n\n```md\n- [ ] an example\n```\n\n~~~\n- [ ] another\n~~~\n- [ ] also real\n";
    assert_eq!(
        items(document),
        [item(1, "real", false), item(2, "also real", false)]
    );
    assert_eq!(ticked(document, "an example", true), None);
}

#[test]
fn a_tick_changes_one_box_and_nothing_else() {
    let document = "Intro\n\n- [ ] first\n  - [ ] second\n\nOutro\n";
    assert_eq!(
        ticked(document, "second", true).as_deref(),
        Some("Intro\n\n- [ ] first\n  - [x] second\n\nOutro\n")
    );
    assert_eq!(
        ticked("1. [x] done already", "done already", false).as_deref(),
        Some("1. [ ] done already"),
        "no trailing newline is added"
    );
}

#[test]
fn an_item_that_is_gone_or_already_so_is_left_alone() {
    let document = "- [x] first\n- [ ] second\n";
    assert_eq!(ticked(document, "first", true), None, "already ticked");
    assert_eq!(ticked(document, "third", true), None, "no such item");
    // Two items of one text: each tick takes the next one still open.
    let twice = "- [ ] same\n- [ ] same\n";
    let once = ticked(twice, "same", true).unwrap();
    assert_eq!(once, "- [x] same\n- [ ] same\n");
    assert_eq!(
        ticked(&once, "same", true).unwrap(),
        "- [x] same\n- [x] same\n"
    );
}

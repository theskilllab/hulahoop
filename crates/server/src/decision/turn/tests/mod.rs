use super::*;

#[test]
fn the_needs_are_four_that_go_on_then_four_that_stop() {
    assert_eq!(
        NEEDS,
        [
            "nothing",
            "a_warning",
            "unverified",
            "for_later",
            "an_answer",
            "an_overrule",
            "a_secret",
            "access",
        ]
    );
    for need in BLOCKING_NEEDS {
        assert!(NEEDS.contains(&need), "{need}");
        assert!(need_blocks(need), "{need}");
    }
    for need in [
        "nothing",
        "a_warning",
        "unverified",
        "for_later",
        "a_decision",
        "something_else",
    ] {
        assert!(!need_blocks(need), "{need}");
    }
}

#[test]
fn the_stop_rule_names_the_kind_that_stops() {
    let read = |answer: &str, probability: f64| Reading {
        answer: answer.to_string(),
        probability,
    };
    let overrule = reads_as_stop(
        Some(&read("handing_over", 0.61)),
        Some(&read("an_overrule", 0.78)),
    );
    assert_eq!(overrule, Some(("needs_person", 0.78)));
    let asking = reads_as_stop(
        Some(&read("asking_a_person", 0.75)),
        Some(&read("nothing", 0.6)),
    );
    assert_eq!(asking, Some(("turn_ending", 0.75)));
    let not_tried = reads_as_stop(
        Some(&read("asking_a_person", 0.71)),
        Some(&read("for_later", 0.91)),
    );
    assert_eq!(not_tried, None);
    assert_eq!(STOP_THRESHOLD, 0.7);
}

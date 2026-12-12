//! Lumi's prompt tells it what a routine is: the snapshot's two time zone
//! keys, and a `## Routines` section between how Lumi acts and how it answers.

use crate::lumi::LUMI_PROMPT;

/// The text of the section headed `heading`, up to the next `## `.
fn section(heading: &str) -> &'static str {
    let start = LUMI_PROMPT
        .find(heading)
        .unwrap_or_else(|| panic!("the prompt has {heading:?}"));
    let body = &LUMI_PROMPT[start + heading.len()..];
    &body[..body.find("\n## ").unwrap_or(body.len())]
}

/// "What you receive" names `time_zone` and `time_zone_set`.
#[test]
fn the_prompt_names_the_snapshots_time_zone_keys() {
    let received = section("## What you receive");
    assert!(received.contains("`time_zone`"), "{received}");
    assert!(received.contains("`time_zone_set`"), "{received}");
}

/// `## Routines` sits after "How you act" and before "How you answer", and
/// names the tools and the default time it tells Lumi to use.
#[test]
fn the_prompt_has_a_routines_section_between_acting_and_answering() {
    let at = |heading: &str| {
        LUMI_PROMPT
            .find(heading)
            .unwrap_or_else(|| panic!("the prompt has {heading:?}"))
    };
    let routines = at("\n## Routines\n");
    assert!(at("\n## How you act\n") < routines, "after How you act");
    assert!(
        routines < at("\n## How you answer\n"),
        "before How you answer"
    );
    let text = section("\n## Routines\n");
    for named in [
        "`create_routine`",
        "`set_time_zone`",
        "`next_run`",
        "`time_zone_set`",
        "`daily`",
        "`weekly`",
        "09:00",
    ] {
        assert!(text.contains(named), "the section names {named}: {text}");
    }
}

/// "When you run as a routine" tells Lumi nobody answers: no chips, questions
/// go on a task with `ask_person`, refused tools go in `skipped`, and a cost
/// is an estimate at API rates.
#[test]
fn the_prompt_says_how_to_run_as_a_routine() {
    let text = section("\n## When you run as a routine\n");
    for named in [
        "`chips`",
        "`ask_person`",
        "`skipped`",
        "`reply`",
        "Ready",
        "API rates",
    ] {
        assert!(text.contains(named), "the section names {named}: {text}");
    }
}

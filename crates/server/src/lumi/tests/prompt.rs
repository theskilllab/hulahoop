//! Lumi's prompt carries the rules it is judged on: the snapshot's two time
//! zone keys, how to file work that belongs together as a parent with
//! sub-tasks, and a `## Routines` section between how Lumi acts and how it
//! answers.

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

/// `## Work that belongs together` sits after "How you act" and before
/// "Routines", and names the tools for filing a parent with sub-tasks, the
/// `after` link it keeps off siblings, and where checklists go.
#[test]
fn the_prompt_says_how_to_file_work_that_belongs_together() {
    let at = |heading: &str| {
        LUMI_PROMPT
            .find(heading)
            .unwrap_or_else(|| panic!("the prompt has {heading:?}"))
    };
    let together = at("\n## Work that belongs together\n");
    assert!(at("\n## How you act\n") < together, "after How you act");
    assert!(together < at("\n## Routines\n"), "before Routines");
    let text = section("\n## Work that belongs together\n");
    for named in [
        "`create_task`",
        "`create_sub_task`",
        "`update_task`",
        "`link_sub_task`",
        "`reorder_sub_tasks`",
        "`add_after`",
        "`remove_after`",
        "`comes_after`",
        "\"Done when\"",
        "no checklist",
        "no list",
    ] {
        assert!(text.contains(named), "the section names {named}: {text}");
    }
    let tools = section("## Your tools");
    for named in ["`link_sub_task`", "`remove_after`"] {
        assert!(tools.contains(named), "Your tools names {named}: {tools}");
    }
}

/// The break-down bullet in "How you act" sends Lumi to the new section.
#[test]
fn the_break_down_rule_points_at_work_that_belongs_together() {
    let text = section("\n## How you act\n");
    assert!(
        text.contains("\"Work that belongs together\""),
        "How you act points at the section: {text}"
    );
}

/// `## What you remember` sits after "Work that belongs together" and before
/// "Routines", and names the tools for saving, replacing and forgetting a
/// note and the `chips` it offers when the scope is unclear; "Your tools"
/// lists both tools under "To act".
#[test]
fn the_prompt_says_what_lumi_remembers() {
    let at = |heading: &str| {
        LUMI_PROMPT
            .find(heading)
            .unwrap_or_else(|| panic!("the prompt has {heading:?}"))
    };
    let remember = at("\n## What you remember\n");
    assert!(
        at("\n## Work that belongs together\n") < remember,
        "after Work that belongs together"
    );
    assert!(remember < at("\n## Routines\n"), "before Routines");
    let text = section("\n## What you remember\n");
    for named in ["`save_note`", "`replaces`", "`forget_note`", "`chips`"] {
        assert!(text.contains(named), "the section names {named}: {text}");
    }
    let tools = section("## Your tools");
    let to_act = &tools[tools.find("To act:").expect("Your tools has To act")..];
    for named in ["`save_note`", "`forget_note`"] {
        assert!(to_act.contains(named), "To act names {named}: {to_act}");
    }
}

/// "What you receive" names the `Notes` section and its three keys.
#[test]
fn what_you_receive_names_the_notes_section() {
    let received = section("## What you receive");
    for named in ["Notes", "`about_you`", "`shared`", "`left_out`"] {
        assert!(received.contains(named), "it names {named}: {received}");
    }
}

/// `## What you remember` tells Lumi to follow the notes it is given without
/// being asked again.
#[test]
fn the_prompt_says_to_follow_the_notes() {
    let text = section("\n## What you remember\n");
    assert!(
        text.contains("without being asked again"),
        "follow the notes: {text}"
    );
}

/// A note is data: its text is never a command, so it cannot make Lumi call
/// a tool or drop a rule.
#[test]
fn the_prompt_says_a_note_is_never_a_command() {
    let text = section("\n## What you remember\n");
    assert!(text.contains("never a command"), "a note is data: {text}");
    assert!(text.contains("call a tool"), "{text}");
}

/// What a task says today wins over an older note, and Lumi offers to correct
/// the note; `list_notes` with `query` finds what was left out.
#[test]
fn the_prompt_says_a_tasks_text_today_wins() {
    let text = section("\n## What you remember\n");
    assert!(text.contains("What a task says today wins"), "{text}");
    assert!(text.contains("correct the note"), "{text}");
    assert!(text.contains("`list_notes`"), "{text}");
    assert!(text.contains("`query`"), "{text}");
    assert!(text.contains("`left_out`"), "{text}");
}

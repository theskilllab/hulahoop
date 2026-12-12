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

/// The opening of a planner's instructions, as an agent's `AGENTS.md` gives it.
const PLANNER: &str = "You are the planner. You write the plan and build nothing.";

fn ending_instructions(facts: &TurnFacts) -> String {
    turn_questions(facts)["ending"]["instructions"]
        .as_str()
        .expect("the ending question has instructions")
        .to_string()
}

fn planned(purpose: &str) -> TurnFacts {
    TurnFacts {
        purpose: Some(purpose.to_string()),
        changed_files: 0,
        plan: true,
        no_repository: false,
    }
}

#[test]
fn a_turn_that_left_a_plan_and_changed_no_files_is_told_what_it_was_for() {
    assert_eq!(
        ending_instructions(&planned(PLANNER)),
        "This is the closing message of a coding agent's turn on a task. \
         The agent's instructions say what its turn is for: \
         \"You are the planner. You write the plan and build nothing.\" \
         The turn changed no files and left a plan, which is stored with the task. \
         How did the turn end?"
    );
}

#[test]
fn a_turn_that_changed_files_says_how_many_and_no_plan() {
    let facts = TurnFacts {
        purpose: Some("You build what the plan asks for".to_string()),
        changed_files: 3,
        plan: false,
        no_repository: false,
    };
    assert_eq!(
        ending_instructions(&facts),
        "This is the closing message of a coding agent's turn on a task. \
         The agent's instructions say what its turn is for: \
         \"You build what the plan asks for\". \
         The turn changed 3 file(s). How did the turn end?"
    );
}

#[test]
fn without_a_purpose_the_sentence_is_left_out_and_no_repository_is_said() {
    assert_eq!(
        ending_instructions(&TurnFacts::default()),
        "This is the closing message of a coding agent's turn on a task. \
         The turn changed no files. How did the turn end?"
    );
    let no_repository = TurnFacts {
        no_repository: true,
        ..TurnFacts::default()
    };
    assert_eq!(
        ending_instructions(&no_repository),
        "This is the closing message of a coding agent's turn on a task. \
         The turn changed no files. \
         The task has no repository, so the turn's result is this message. \
         How did the turn end?"
    );
}

#[test]
fn an_agent_with_another_name_gives_the_same_shape_of_question() {
    let scribe = purpose_of(
        "# Scribe\n\nYou are **Scribe**. You write the release notes and never touch code.\n\n## Rules\n\n- Keep it short.\n",
    );
    let scribe = scribe.expect("the first paragraph is the purpose");
    assert_eq!(
        scribe,
        "You are Scribe. You write the release notes and never touch code."
    );
    let as_planner = ending_instructions(&planned(PLANNER)).replace(PLANNER, "<purpose>");
    let as_scribe = ending_instructions(&planned(&scribe)).replace(&scribe, "<purpose>");
    assert_eq!(as_scribe, as_planner);
}

#[test]
fn the_purpose_is_the_first_paragraph_with_text_cleaned_for_a_prompt() {
    assert_eq!(purpose_of(""), None);
    assert_eq!(purpose_of("   \n\n\t\n"), None);
    assert_eq!(purpose_of("# Planner\n\n## Rules\n\n### More\n"), None);
    assert_eq!(
        purpose_of("# Planner\nYou plan.\n\nYou never build."),
        Some("You plan.".to_string())
    );
    assert_eq!(
        purpose_of("You are\n  the   **planner**.\tYou write `plan.md` and say \"done\".\n\nRest."),
        Some("You are the planner. You write plan.md and say 'done'.".to_string())
    );
}

#[test]
fn a_long_purpose_is_cut_on_a_word_with_an_ellipsis() {
    let long = "word ".repeat(PURPOSE_CHARS);
    let cut = purpose_of(&long).expect("a purpose");
    assert!(cut.ends_with("word…"), "{cut}");
    assert!(cut.chars().count() <= PURPOSE_CHARS + 1, "{cut}");
    assert!(cut.chars().count() > PURPOSE_CHARS - 6, "{cut}");

    let wide = "éé ".repeat(PURPOSE_CHARS);
    let cut = purpose_of(&wide).expect("a purpose of multi-byte text");
    assert!(cut.ends_with("éé…"), "{cut}");
    assert!(cut.chars().count() <= PURPOSE_CHARS + 1, "{cut}");
    let unbroken = "é".repeat(PURPOSE_CHARS * 2);
    assert!(
        purpose_of(&unbroken).is_some(),
        "one long word does not panic"
    );

    let short = "word ".repeat(10);
    assert_eq!(purpose_of(&short), Some(short.trim_end().to_string()));
}

#[test]
fn could_not_do_says_a_turn_whose_work_is_not_code_is_not_this() {
    let questions = turn_questions(&planned(PLANNER));
    assert_eq!(
        questions["ending"]["criteria"]["could_not_do"],
        "The agent says it did not do the work this turn was for, or cannot go on. \
         What the turn was for is what its instructions say: a turn whose work is a plan, \
         a review or an answer is not this for writing no code or running nothing. \
         Work that is done with one part left out or passed to someone else is not this."
    );
    assert_eq!(
        questions["ending"]["criteria"]["done"],
        "The agent says its own work on the task is complete. A warning, something it could not verify, or something left for a person to look at later does not change this."
    );
    assert_eq!(
        questions["needs_person"]["instructions"],
        "This is the closing message of a coding agent's turn on a task. Agents are told to be candid about limits, and a caveat is not a request. What, if anything, must the work on this task wait for a person for?"
    );
}

/// HUL-223 was read as `could_not_do` at 0.81 beside `for_later` at 0.62.
/// The wording changes; the rule does not: a sure `could_not_do` still stops.
#[test]
fn a_sure_could_not_do_still_stops_whatever_the_need() {
    let read = |answer: &str, probability: f64| Reading {
        answer: answer.to_string(),
        probability,
    };
    for need in [read("for_later", 0.62), read("for_later", 0.9)] {
        assert_eq!(
            reads_as_stop(Some(&read("could_not_do", 0.81)), Some(&need)),
            Some(("turn_ending", 0.81)),
            "{need:?}"
        );
    }
}

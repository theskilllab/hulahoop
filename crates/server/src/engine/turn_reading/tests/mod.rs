use super::*;
use crate::decision::Reading;

fn read_as(ending: Option<(&str, f64)>, needs: Option<(&str, f64)>) -> TurnReading {
    let answer = |(answer, probability): (&str, f64)| {
        (
            Uuid::now_v7(),
            Reading {
                answer: answer.to_string(),
                probability,
            },
        )
    };
    TurnReading {
        model: "typesafe/jev-1.14".to_string(),
        ending: ending.map(answer),
        needs_person: needs.map(answer),
    }
}

#[test]
fn an_agreeing_reading_stops_nothing() {
    let reading = read_as(Some(("done", 0.99)), Some(("nothing", 0.99)));
    assert_eq!(stop_for(&reading), None);
}

#[test]
fn a_sure_ending_stops_at_the_threshold_and_not_below() {
    for ending in ["asking_a_person", "could_not_do"] {
        let at = stop_for(&read_as(Some((ending, STOP_THRESHOLD)), None));
        assert_eq!(at.map(|stop| stop.probability), Some(STOP_THRESHOLD));
        let below = stop_for(&read_as(Some((ending, 0.69)), None));
        assert_eq!(below, None, "{ending}");
    }
}

/// The need is weighed first, because it says which of the two reasons
/// applies.
#[test]
fn a_blocking_need_is_weighed_before_the_ending() {
    let reading = read_as(Some(("could_not_do", 0.75)), Some(("a_secret", 0.95)));
    let stop = stop_for(&reading).unwrap();
    assert_eq!(stop.decision, reading.needs_person.unwrap().0);
    assert_eq!(
        stop.read,
        "unable to go on without a secret, key or sign-in only you can give"
    );
}

#[test]
fn each_blocking_need_stops_at_the_threshold_and_not_below() {
    for need in ["an_answer", "an_overrule", "a_secret", "access"] {
        let reading = read_as(Some(("done", 0.99)), Some((need, 0.7)));
        let stop = stop_for(&reading).unwrap_or_else(|| panic!("{need} at 0.7 stops"));
        assert_eq!(stop.decision, reading.needs_person.unwrap().0, "{need}");
        assert_eq!(stop.probability, 0.7, "{need}");
        let below = read_as(Some(("done", 0.99)), Some((need, 0.69)));
        assert_eq!(stop_for(&below), None, "{need} at 0.69");
    }
}

#[test]
fn a_caveat_stops_nothing_however_sure() {
    for need in ["nothing", "a_warning", "unverified", "for_later"] {
        let reading = read_as(Some(("done", 0.99)), Some((need, 0.99)));
        assert_eq!(stop_for(&reading), None, "{need}");
    }
}

/// HUL-193 (Developer): an ending read as asking a person is let through
/// when the need question is sure the message only reports.
#[test]
fn asking_does_not_stop_when_the_need_is_surely_a_caveat() {
    let sure = read_as(Some(("asking_a_person", 0.9)), Some(("for_later", 0.7)));
    assert_eq!(stop_for(&sure), None);

    let unsure = read_as(Some(("asking_a_person", 0.9)), Some(("for_later", 0.69)));
    let stop = stop_for(&unsure).expect("an unsure caveat does not overrule");
    assert_eq!(stop.decision, unsure.ending.unwrap().0);
    assert_eq!(stop.read, "unable to go on until you answer");

    let unread = read_as(Some(("asking_a_person", 0.9)), None);
    let stop = stop_for(&unread).expect("no need reading does not overrule");
    assert_eq!(stop.read, "unable to go on until you answer");
}

/// "Could not do" says the work is not there; no reading of what a person
/// must supply contradicts that.
#[test]
fn could_not_do_stops_whatever_the_need_says() {
    let reading = read_as(Some(("could_not_do", 0.75)), Some(("for_later", 0.95)));
    let stop = stop_for(&reading).expect("could not do stops");
    assert_eq!(stop.decision, reading.ending.unwrap().0);
    assert_eq!(
        stop.read,
        "unable to go on: it says the work could not be done"
    );
}

/// The retired answers are never offered; a fresh reading that still gives
/// one stops nothing.
#[test]
fn a_retired_answer_stops_nothing() {
    for need in ["a_decision", "something_else"] {
        let reading = read_as(Some(("done", 0.99)), Some((need, 0.99)));
        assert_eq!(stop_for(&reading), None, "{need}");
    }
}

/// A task blocked on a stop from before the change keeps its words.
#[test]
fn rows_stored_under_the_retired_answers_still_have_words() {
    assert_eq!(
        reading_words("needs_person", "a_decision").as_deref(),
        Some("needing a decision or an answer from you")
    );
    assert_eq!(
        reading_words("needs_person", "something_else").as_deref(),
        Some("needing something only a person can supply")
    );
}

#[test]
fn every_stop_reads_as_one_of_the_two_reasons() {
    let words = [
        (
            "needs_person",
            "an_answer",
            "unable to go on without an answer or a decision from you",
        ),
        (
            "needs_person",
            "a_secret",
            "unable to go on without a secret, key or sign-in only you can give",
        ),
        (
            "needs_person",
            "access",
            "unable to go on without access or a permission only you can grant",
        ),
        (
            "needs_person",
            "an_overrule",
            "having made a choice you may want to overrule",
        ),
        (
            "turn_ending",
            "asking_a_person",
            "unable to go on until you answer",
        ),
        (
            "turn_ending",
            "could_not_do",
            "unable to go on: it says the work could not be done",
        ),
    ];
    for (kind, answer, expected) in words {
        assert_eq!(
            reading_words(kind, answer).as_deref(),
            Some(expected),
            "{kind}/{answer}"
        );
    }
}

/// Done when 3: the note on HUL-195's stop names the second reason.
#[test]
fn the_note_for_a_choice_to_overrule_names_that_reason() {
    let reading = read_as(Some(("handing_over", 0.61)), Some(("an_overrule", 0.78)));
    let stop = stop_for(&reading).expect("a choice to overrule stops");
    let note = stop_note("typesafe/jev-1.14", "Architect", Some("Builder"), &stop);
    assert!(!note.contains("above"), "{note}");
    assert_eq!(
        note,
        "Jev read Architect's closing message as having made a choice you may want to overrule (0.78), though the turn was recorded as done, so the task waits for you instead of going to the next agent. The message is Architect's last message. Send an answer to Architect to give it another turn with your answer, or continue to Builder if the turn was finished."
    );
}

/// With nobody next (the task goes to a person), the note says only
/// "continue", as the card's button does.
#[test]
fn the_note_with_no_next_agent_says_continue() {
    let stop = Stop {
        decision: Uuid::now_v7(),
        probability: 0.81,
        read: "unable to go on until you answer".to_string(),
    };
    let note = stop_note("typesafe/jev-1.14", "Proofer", None, &stop);
    assert!(!note.contains("above"), "{note}");
    assert_eq!(
        note,
        "Jev read Proofer's closing message as unable to go on until you answer (0.81), though the turn was recorded as done, so the task waits for you instead of going to the next agent. The message is Proofer's last message. Send an answer to Proofer to give it another turn with your answer, or continue if the turn was finished."
    );
}

/// A parked turn's note suggests "asking" only for an answer that stops; a
/// sure caveat reads as finished.
#[test]
fn a_caveat_is_not_read_as_asking_in_a_parked_turn() {
    let warned = read_as(Some(("done", 0.95)), Some(("a_warning", 0.9)));
    assert_eq!(warned.asks(), None);
    assert_eq!(
        warned.finished(),
        Some((warned.ending.as_ref().unwrap().0, 0.95))
    );

    let asked = read_as(Some(("done", 0.95)), Some(("an_answer", 0.85)));
    assert_eq!(
        asked.asks(),
        Some((asked.needs_person.as_ref().unwrap().0, 0.85))
    );
    assert_eq!(asked.finished(), None);
}

#[test]
fn a_need_stops_a_turn_the_ending_reads_as_done() {
    let reading = read_as(Some(("done", 0.9)), Some(("access", 0.8)));
    let stop = stop_for(&reading).unwrap();
    assert_eq!(stop.decision, reading.needs_person.unwrap().0);
    assert_eq!(
        stop.read,
        "unable to go on without access or a permission only you can grant"
    );
}

#[test]
fn a_review_or_handover_reading_never_stops() {
    for ending in ["approved", "changes_requested", "handing_over", "done"] {
        let reading = read_as(Some((ending, 0.99)), Some(("nothing", 0.99)));
        assert_eq!(stop_for(&reading), None, "{ending}");
    }
    assert_eq!(stop_for(&read_as(None, None)), None);
}

#[test]
fn the_note_names_the_model_the_agent_and_the_confidence() {
    let stop = Stop {
        decision: Uuid::now_v7(),
        probability: 0.75,
        read: "asking you something".to_string(),
    };
    let note = stop_note("typesafe/jev-1.14", "Developer", Some("Reviewer"), &stop);
    assert!(note.starts_with(
        "Jev read Developer's closing message as asking you something (0.75), though the turn was recorded as done"
    ));
}

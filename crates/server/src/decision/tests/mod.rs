use super::*;

#[test]
fn a_choice_reads_as_its_winner_and_that_winners_probability() {
    let answer = json!({
        "type": "choice",
        "choice": "asking_a_person",
        "probabilities": { "done": 0.04, "asking_a_person": 0.93, "approved": 0.03 },
        "confidence": 0.9
    });
    let read = reading(&answer).unwrap();
    assert_eq!(read.answer, "asking_a_person");
    assert_eq!(read.probability, 0.93);
    assert!(read.is("asking_a_person"));
    assert!(!read.is("done"));
}

#[test]
fn a_yes_or_no_reads_as_the_likelier_side() {
    let yes = reading(&json!({ "type": "noul", "noul": 0.96 })).unwrap();
    assert_eq!((yes.answer.as_str(), yes.probability), ("yes", 0.96));
    let no = reading(&json!({ "type": "noul", "noul": 0.1 })).unwrap();
    assert_eq!(no.answer, "no");
    assert!((no.probability - 0.9).abs() < 1e-9);
    // Sure of neither: an answer, but not one to act on.
    let unsure = reading(&json!({ "type": "noul", "noul": 0.6 })).unwrap();
    assert!(!unsure.is("yes"));
}

#[test]
fn a_refusal_or_an_unexpected_shape_is_no_answer() {
    assert_eq!(reading(&json!({ "type": "refusal" })), None);
    assert_eq!(reading(&json!({ "type": "choice" })), None);
    assert_eq!(reading(&json!({ "type": "score", "score": 2.0 })), None);
    assert_eq!(reading(&json!("done")), None);
}

#[test]
fn a_long_message_is_shown_from_its_end() {
    let long = format!("{}THE END", "é".repeat(STATE_CHARS + 500));
    let shown = tail(&long);
    assert_eq!(shown.chars().count(), STATE_CHARS);
    assert!(shown.ends_with("THE END"));
    assert_eq!(tail("short"), "short");
}

#[test]
fn models_are_named_the_way_people_say_them() {
    assert_eq!(short_name("typesafe/jev-1.14"), "Jev");
    assert_eq!(short_name("typesafe/jev-1.14-20261014"), "Jev");
    assert_eq!(short_name("cloudflare/clef"), "Clef");
    assert_eq!(short_name("cloudflare/clef-flash"), "Clef Flash");
    assert_eq!(short_name("someone/else"), "the decision model");
}

#[test]
fn every_ending_and_failure_is_an_option_of_its_question() {
    let turn = turn_questions(&TurnFacts::default());
    for ending in ENDINGS {
        assert!(turn["ending"]["criteria"][ending].is_string(), "{ending}");
    }
    for need in NEEDS {
        assert!(turn["needs_person"]["criteria"][need].is_string(), "{need}");
    }
    let split = split_answer_questions();
    for option in SPLIT_ANSWERS {
        assert!(
            split["split_answer"]["criteria"][option].is_string(),
            "{option}"
        );
    }
    let failure = failure_questions();
    for category in FAILURES {
        assert!(
            failure["failure"]["criteria"][category].is_string(),
            "{category}"
        );
    }
}

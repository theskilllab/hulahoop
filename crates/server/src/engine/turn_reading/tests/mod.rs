use super::*;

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

#[test]
fn the_ending_is_weighed_before_what_a_person_must_supply() {
    let reading = read_as(Some(("could_not_do", 0.75)), Some(("a_secret", 0.95)));
    let stop = stop_for(&reading).unwrap();
    assert_eq!(stop.decision, reading.ending.unwrap().0);
    assert_eq!(stop.read, "saying the work could not be done");
}

#[test]
fn a_need_stops_a_turn_the_ending_reads_as_done() {
    let reading = read_as(Some(("done", 0.9)), Some(("access", 0.8)));
    let stop = stop_for(&reading).unwrap();
    assert_eq!(stop.decision, reading.needs_person.unwrap().0);
    assert_eq!(
        stop.read,
        "needing access or a permission only you can grant"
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
    let note = stop_note("typesafe/jev-1.14", "Developer", &stop);
    assert!(note.starts_with(
        "Jev read Developer's closing message as asking you something (0.75), though the turn was recorded as done"
    ));
}

//! The installing half of `hulahoop update` for an unpacked binary, through
//! the fake host: what is checked before the fetch, the end with nothing
//! running, and each way the old version is put back.

use crate::update::tests::apply::{message, unpacked, update, Fake, NEW, OLD};

const NOT_WRITABLE: &str =
    "/tmp/release cannot be written, so the hulahoop in it cannot be replaced. Nothing was installed.";
const DID_NOT_ANSWER: &str = "Hulahoop 0.5.0 did not answer within 60s.";
const NOT_IN_PLACE: &str = "Hulahoop 0.5.0 could not be put in place.";

/// A host whose swap and put back restart nothing: no `up` runs.
fn nothing_running() -> Fake {
    let mut host = Fake::new();
    host.live = false;
    host.restarts = false;
    host.restarts_after_put_back = false;
    host
}

#[tokio::test]
async fn ready_comes_before_the_fetch_and_its_refusal_stops_there() {
    for wait_flag in [false, true] {
        let mut host = Fake::new();
        host.ready_error = Some(NOT_WRITABLE.to_string());

        let error = message(update(&mut host, &unpacked(), wait_flag).await);

        assert!(error.contains(NOT_WRITABLE), "wait {wait_flag}: {error}");
        assert_eq!(host.count("ready"), 1, "{:?}", host.calls);
        for call in ["fetch", "authorize", "hold", "back_up", "swap"] {
            assert_eq!(host.count(call), 0, "no {call}: {:?}", host.calls);
        }
    }
}

#[tokio::test]
async fn with_nothing_running_the_files_are_in_place_and_nothing_is_confirmed() {
    let mut host = nothing_running();

    update(&mut host, &unpacked(), false)
        .await
        .expect("the update ends well");

    let ready = host.position("ready").unwrap();
    assert!(ready < host.position("fetch").unwrap(), "{:?}", host.calls);
    assert_eq!(host.count("swap"), 1, "{:?}", host.calls);
    assert_eq!(host.confirms, 0, "no confirm: {:?}", host.calls);
    assert_eq!(host.count("put_back"), 0, "{:?}", host.calls);
    assert_eq!(
        host.said.last().map(String::as_str),
        Some("Hulahoop 0.5.0 is in place. Start it with hulahoop up."),
        "{:?}",
        host.said
    );
}

#[tokio::test]
async fn a_restarted_up_that_answers_the_new_version_is_running() {
    let mut host = Fake::new();

    update(&mut host, &unpacked(), false)
        .await
        .expect("the update ends well");

    assert_eq!(host.installed, NEW);
    assert_eq!(
        host.said.last().map(String::as_str),
        Some("Hulahoop 0.5.0 is running."),
        "{:?}",
        host.said
    );
}

#[tokio::test]
async fn a_new_version_that_never_answers_is_put_back_and_running() {
    let mut host = Fake::new();
    host.new_answers = false;

    let error = message(update(&mut host, &unpacked(), false).await);

    assert_eq!(
        error,
        format!("{DID_NOT_ANSWER} 0.4.0 is back in place and running.")
    );
    assert_eq!(host.installed, OLD);
    assert!(host.count("release_hold") >= 1, "{:?}", host.calls);
}

#[tokio::test]
async fn an_old_version_that_does_not_answer_either_says_where_to_look() {
    let mut host = Fake::new();
    host.new_answers = false;
    host.old_answers = false;

    let error = message(update(&mut host, &unpacked(), false).await);

    assert_eq!(
        error,
        format!("{DID_NOT_ANSWER} 0.4.0 is back in place, but it has not answered either; look at the terminal hulahoop up runs in.")
    );
    assert_eq!(host.confirms, 120, "60 tries for each: {:?}", host.calls);
}

#[tokio::test]
async fn put_back_with_no_up_left_says_how_to_start_it() {
    let mut host = Fake::new();
    host.new_answers = false;
    host.restarts_after_put_back = false;

    let error = message(update(&mut host, &unpacked(), false).await);

    assert_eq!(
        error,
        format!("{DID_NOT_ANSWER} 0.4.0 is back in place. Start it with hulahoop up.")
    );
}

#[tokio::test]
async fn a_failed_put_back_names_the_file_to_rename() {
    let mut host = Fake::new();
    host.new_answers = false;
    host.put_back_ok = false;

    let error = message(update(&mut host, &unpacked(), false).await);

    assert_eq!(
        error,
        format!("{DID_NOT_ANSWER} Putting 0.4.0 back failed: rename /data/install/previous to hulahoop by hand.")
    );
}

#[tokio::test]
async fn a_failed_swap_skips_the_confirm_and_puts_back() {
    let mut host = nothing_running();
    host.swap_ok = false;

    let error = message(update(&mut host, &unpacked(), false).await);

    assert_eq!(
        error,
        format!("{NOT_IN_PLACE} 0.4.0 is back in place. Start it with hulahoop up.")
    );
    assert_eq!(host.confirms, 0, "no confirm: {:?}", host.calls);
    assert_eq!(host.count("put_back"), 1, "{:?}", host.calls);
}

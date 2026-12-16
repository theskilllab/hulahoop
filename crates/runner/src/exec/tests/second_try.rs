use super::concurrent_runs::{
    closing, nothing_recorded, tool_turn, tools_up, verdict_recorded, Answer,
};
use serde_json::json;
use std::sync::Arc;

/// A harness that quits on an error is started once more in the same
/// session, told it was cut off, and the second try's ending is the turn's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_its_harness_cut_off_is_started_once_more() {
    let script = format!(
        "if [ \"$HULAHOOP_TURN_PASS\" = again ]; then\n{}\nelse\necho 'refused' >&2\nexit 1\nfi",
        closing("Finished after all.")
    );
    let turn = tool_turn("cut-off", &script, tools_up(), verdict_recorded()).await;
    let body = &turn.completion;
    assert_eq!(turn.passes, ["first", "again"], "{body}");
    assert_eq!(body["status"], "succeeded", "{}", body["error"]);
    assert_eq!(body["exit_code"], 0);
    assert_eq!(body["tried_again"], true);
    assert!(body["error"].is_null(), "{body}");
    assert_eq!(body["body"], "Finished after all.");
    let told = turn.prompts[1]["payload"]["text"]
        .as_str()
        .unwrap_or_default();
    assert!(told.contains("cut off"), "{told}");
}

/// A turn that fails twice fails: it is started twice and no more, says it
/// was tried again, and is not asked to record anything.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_that_quits_twice_fails_and_is_not_reminded() {
    let turn = tool_turn(
        "quits-twice",
        "echo 'it broke' >&2\nexit 3",
        tools_up(),
        nothing_recorded(),
    )
    .await;
    assert_eq!(turn.passes, ["first", "again"], "{}", turn.completion);
    assert_eq!(turn.completion["status"], "failed");
    assert_eq!(turn.completion["exit_code"], 3);
    assert_eq!(turn.completion["tried_again"], true);
    assert_ne!(turn.completion["reminded"], true);
}

/// A second try that ends cleanly without its tool call is reminded like
/// any other turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_try_that_owes_its_result_is_reminded() {
    let script = format!(
        "if [ -z \"$HULAHOOP_TURN_PASS\" ]; then\nexit 1\nelse\n{}\nfi",
        closing("The handover: what I did, and the checks I ran.")
    );
    let turn = tool_turn("cut-off-owes", &script, tools_up(), nothing_recorded()).await;
    assert_eq!(
        turn.passes,
        ["first", "again", "reminder"],
        "{}",
        turn.completion
    );
    assert_eq!(turn.completion["tried_again"], true);
    assert_eq!(turn.completion["reminded"], true);
}

/// A turn that returned its task to an earlier agent has recorded how it
/// ends, so it is not reminded to record a verdict: obeying the reminder
/// would replace the return.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_that_recorded_a_return_is_not_reminded() {
    let returned: Answer = Arc::new(|_| {
        (
            200,
            json!({
                "verdict": null,
                "question": null,
                "commit_title": null,
                "return_to": "01a27e1b-0000-7000-8000-000000000001",
            }),
        )
    });
    let script = closing("The plan is out of date; returned to the Architect.");
    let turn = tool_turn("returned", &script, tools_up(), returned).await;
    let body = &turn.completion;
    assert_eq!(turn.passes, ["first"], "{body}");
    assert_eq!(body["status"], "succeeded", "{}", body["error"]);
    assert_eq!(body["reminded"], false, "{body}");
}

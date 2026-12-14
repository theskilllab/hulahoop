//! `Release.ci`: the CI line of a draft's commit as GitHub reports it, asked
//! only when the field is selected, and a refusal shown rather than raised.

use super::{world, World, FIELDS};
use serde_json::{json, Value};

/// A saved draft `v0.2.0` of `app`; its id.
async fn draft(w: &World) -> Value {
    w.create(w.new_release("v0.2.0", json!({}))).await.unwrap()["id"].clone()
}

/// `release(id) { ci }`, with every other field of the release beside it.
async fn read_ci(w: &World, id: &Value) -> Value {
    let query = format!(
        "query($id: ID!) {{ release(id: $id) {{ {FIELDS} ci {{ state failedCheck problem }} }} }}"
    );
    w.gql(&query, json!({ "id": id })).await.unwrap()["release"].clone()
}

fn run(name: &str, status: &str, conclusion: Option<&str>) -> Value {
    json!({ "name": name, "status": status, "conclusion": conclusion })
}

fn set_checks(w: &World, check_runs: Vec<Value>, combined: Value) {
    let mut fake = w.fake.lock().unwrap();
    fake.check_runs = check_runs;
    fake.combined = combined;
}

#[tokio::test]
async fn the_ci_line_answers_passing_running_and_no_result() {
    let w = world().await;
    let id = draft(&w).await;

    assert_eq!(
        read_ci(&w, &id).await["ci"],
        json!({ "state": "NONE", "failedCheck": null, "problem": null })
    );

    set_checks(
        &w,
        vec![run("build", "completed", Some("success"))],
        Value::Null,
    );
    assert_eq!(
        read_ci(&w, &id).await["ci"],
        json!({ "state": "PASSING", "failedCheck": null, "problem": null })
    );

    set_checks(&w, vec![run("build", "in_progress", None)], Value::Null);
    assert_eq!(
        read_ci(&w, &id).await["ci"],
        json!({ "state": "RUNNING", "failedCheck": null, "problem": null })
    );
}

#[tokio::test]
async fn a_failing_check_run_is_named_and_a_passing_one_before_it_is_not() {
    let w = world().await;
    let id = draft(&w).await;
    set_checks(
        &w,
        vec![
            run("lint", "completed", Some("success")),
            run("unit tests", "completed", Some("failure")),
            run("docs", "completed", Some("timed_out")),
        ],
        Value::Null,
    );
    assert_eq!(
        read_ci(&w, &id).await["ci"],
        json!({ "state": "FAILING", "failedCheck": "unit tests", "problem": null })
    );
}

#[tokio::test]
async fn a_failing_commit_status_is_named_by_its_context() {
    let w = world().await;
    let id = draft(&w).await;
    set_checks(
        &w,
        Vec::new(),
        json!({
            "state": "failure",
            "statuses": [
                { "context": "deploy/preview", "state": "success" },
                { "context": "ci/legacy", "state": "error" },
            ],
        }),
    );
    assert_eq!(
        read_ci(&w, &id).await["ci"],
        json!({ "state": "FAILING", "failedCheck": "ci/legacy", "problem": null })
    );
}

#[tokio::test]
async fn checks_github_refuses_are_no_result_with_a_problem_and_the_release_still_reads() {
    let w = world().await;
    let id = draft(&w).await;
    let plain = w.read(&id).await;
    w.fake.lock().unwrap().checks_down = true;

    let release = read_ci(&w, &id).await;
    assert_eq!(release["ci"]["state"], "NONE");
    assert_eq!(release["ci"]["failedCheck"], Value::Null);
    let problem = release["ci"]["problem"].as_str().unwrap();
    assert!(
        problem.starts_with("GitHub would not show the checks: "),
        "{problem}"
    );
    assert_eq!(release["version"], "v0.2.0");
    assert_eq!(release["tasks"], plain["tasks"]);
    assert_eq!(release["notes"], plain["notes"]);
}

#[tokio::test]
async fn a_list_that_does_not_select_ci_asks_github_for_no_checks() {
    let w = world().await;
    let id = draft(&w).await;
    set_checks(
        &w,
        vec![run("build", "completed", Some("success"))],
        Value::Null,
    );

    assert_eq!(w.list().await.as_array().unwrap().len(), 1);
    assert_eq!(w.check_run_reads(), 0);

    read_ci(&w, &id).await;
    assert_eq!(w.check_run_reads(), 1, "the fake counts check-run reads");
}

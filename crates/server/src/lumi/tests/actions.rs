//! How a changing call Lumi made is told: the panel's row ("Moved EX-3 to
//! todo") and the task's activity row ("moved this task to todo"), from the
//! tool's entry in `mcp/effects.rs` and the recorded arguments.
use crate::lumi::actions::told;
use serde_json::json;

/// The two sentences for `tool` called with `arguments`.
fn sentences(tool: &str, arguments: &str, key: Option<&str>, touched: bool) -> (String, String) {
    let told = told(tool, arguments, key, touched)
        .unwrap_or_else(|| panic!("{tool} is told as an action"));
    (told.text, told.activity)
}

fn pair(text: &str, activity: &str) -> (String, String) {
    (text.to_string(), activity.to_string())
}

#[test]
fn a_move_names_the_task_and_its_status() {
    let arguments = json!({"task": "EX-3", "status": "todo"}).to_string();
    let told = told("move_task", &arguments, Some("EX-3"), true).expect("an action");
    assert_eq!(told.text, "Moved EX-3 to todo");
    assert_eq!(told.activity, "moved this task to todo");
    assert_eq!(told.group, None);
    assert!(!told.never, "a move can be undone when offered");
}

#[test]
fn a_retry_is_started_and_can_never_be_undone() {
    let arguments = json!({"task": "EX-3"}).to_string();
    let told = told("retry_run", &arguments, Some("EX-3"), true).expect("an action");
    assert_eq!(
        (told.text.as_str(), told.activity.as_str()),
        ("Started EX-3", "started this task")
    );
    assert!(told.never);
    let cancel = told_never("cancel_run");
    assert!(cancel, "cancel_run can never be undone");
}

fn told_never(tool: &str) -> bool {
    told(tool, "{}", Some("EX-3"), true)
        .expect("an action")
        .never
}

#[test]
fn a_call_that_touched_no_task_writes_its_verb_whole() {
    let arguments = json!({"id": "n-1", "archived": true}).to_string();
    assert_eq!(
        sentences("archive_note", &arguments, None, false),
        pair("Archived a note", "archived a note")
    );
}

#[test]
fn a_new_sub_task_names_the_parent_the_sub_task_and_its_group() {
    let arguments = json!({"task": "EX-3", "sub_task": "EX-9"}).to_string();
    assert_eq!(
        sentences("link_sub_task", &arguments, Some("EX-3"), true),
        pair(
            "Gave EX-3 the sub-task EX-9",
            "gave this task the sub-task EX-9"
        )
    );
    let arguments = json!({"task": "EX-3", "title": "Write the parser"}).to_string();
    let told = told("create_sub_task", &arguments, Some("EX-3"), true).expect("an action");
    assert_eq!(told.text, "Created a sub-task of EX-3");
    assert_eq!(told.group, Some("New sub-tasks"));
}

/// P1: a refusal before the task resolved names the task as written.
#[test]
fn the_key_is_taken_from_the_task_argument_when_no_task_was_touched() {
    let arguments = json!({"task": "  EX-404 ", "status": "todo"}).to_string();
    assert_eq!(
        sentences("move_task", &arguments, None, false),
        pair("Moved EX-404 to todo", "moved EX-404 to todo")
    );
    let long = "t".repeat(50);
    let arguments = json!({"task": long, "status": "todo"}).to_string();
    let (text, _) = sentences("move_task", &arguments, None, false);
    assert_eq!(
        text,
        format!("Moved {} to todo", "t".repeat(40)),
        "cut to 40"
    );
}

#[test]
fn a_new_task_with_no_key_is_created_a_task() {
    let arguments = json!({"title": "Write the parser"}).to_string();
    assert_eq!(
        sentences("create_task", &arguments, None, false),
        pair("Created a task", "created a task")
    );
    let (text, activity) = sentences("create_task", &arguments, Some("EX-12"), true);
    assert_eq!(
        (text.as_str(), activity.as_str()),
        ("Created EX-12", "created this task")
    );
}

/// P2: arguments cut at 4,096 bytes do not parse, and a missing argument
/// leaves nothing to fill in: either way the whole `rest` goes.
#[test]
fn unparsable_or_missing_arguments_drop_the_rest() {
    let cut = r#"{"task": "EX-3", "status": "to"#;
    assert_eq!(
        sentences("move_task", cut, Some("EX-3"), true),
        pair("Moved EX-3", "moved this task")
    );
    let missing = json!({"task": "EX-3"}).to_string();
    assert_eq!(
        sentences("move_task", &missing, Some("EX-3"), true),
        pair("Moved EX-3", "moved this task")
    );
}

/// P2: a scalar that is not a string is written by its JSON text, and any
/// value is cut to 80 characters.
#[test]
fn placeholders_take_scalars_by_their_json_text_and_are_cut() {
    let number = json!({"task": "EX-3", "status": 5}).to_string();
    assert_eq!(
        sentences("move_task", &number, Some("EX-3"), true).0,
        "Moved EX-3 to 5"
    );
    let long = "p".repeat(100);
    let arguments = json!({"task": "EX-3", "priority": long}).to_string();
    assert_eq!(
        sentences("set_priority", &arguments, Some("EX-3"), true).0,
        format!("Changed the priority of EX-3 to {}", "p".repeat(80))
    );
}

#[test]
fn a_reading_tool_is_not_an_action() {
    assert!(told("read_task", r#"{"task": "EX-3"}"#, Some("EX-3"), true).is_none());
    assert!(told("list_tasks", "{}", None, false).is_none());
}

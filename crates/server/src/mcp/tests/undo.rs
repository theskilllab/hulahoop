//! `undo.rs` builds the inverse person tool call of a change from the task as
//! it was before it. The arguments name things by id (P11), and a builder
//! offers nothing when the change cannot be put back by a call (P12, P16,
//! P17).

use crate::db::Db;
use crate::engine::Engine;
use crate::mcp::undo::{self, UndoCall};
use crate::model::Issue;
use crate::tasks::NewIssue;
use hulahoop_core::IssueStatus;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::{env, fs};
use uuid::Uuid;

/// Every move declared both ways except In progress → In review, so that
/// only the condition a test names keeps `moved` from offering an Undo.
const WORKFLOW: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: To do\n\n## To do\n\nUsers: human\n\nNext: In progress\n\nNext: Backlog\n\n## In progress\n\nUsers: human\n\nNext: In review\n\nNext: To do\n\n## Blocked\n\nUsers: human\n\nNext: In progress\n\n## In review\n\nUsers: human\n\nNext: Done\n\n## Done\n\nUsers: human\n\nNext: In review\n";

struct World {
    engine: Engine,
    issue: Issue,
    directory: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

/// A task as `create_issue` files it, in a workspace with `WORKFLOW`.
async fn world() -> World {
    let directory = env::temp_dir().join(format!("hulahoop-mcp-undo-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let engine = Engine::new(db);
    engine.set_workflow(workspace, WORKFLOW).await.unwrap();
    let issue = engine
        .create_issue(NewIssue {
            workspace_id: Some(workspace),
            title: "Write the parser".into(),
            body: "The old body.".into(),
            priority: Some("low".into()),
            ..NewIssue::default()
        })
        .await
        .unwrap();
    World {
        engine,
        issue,
        directory,
    }
}

fn call(undo: &UndoCall) -> (&str, Value) {
    (undo.tool, undo.arguments.clone())
}

fn with_status(issue: &Issue, status: IssueStatus) -> Issue {
    let mut moved = issue.clone();
    moved.status = status.as_str().to_string();
    moved
}

#[tokio::test]
async fn priority_puts_back_the_priority_it_had() {
    let w = world().await;
    assert_eq!(
        call(&undo::priority(&w.issue)),
        (
            "set_priority",
            json!({"task": w.issue.id.to_string(), "priority": "low"})
        )
    );
}

#[tokio::test]
async fn text_puts_back_only_the_fields_that_were_given() {
    let w = world().await;
    let task = w.issue.id.to_string();
    assert_eq!(
        call(&undo::text(&w.issue, true, false)),
        (
            "update_task",
            json!({"task": task, "title": "Write the parser"})
        )
    );
    assert_eq!(
        call(&undo::text(&w.issue, false, true)),
        (
            "update_task",
            json!({"task": task, "body": "The old body."})
        )
    );
    assert_eq!(
        call(&undo::text(&w.issue, true, true)),
        (
            "update_task",
            json!({"task": task, "title": "Write the parser", "body": "The old body."})
        )
    );
}

#[tokio::test]
async fn text_keeps_a_long_body_whole() {
    let w = world().await;
    let mut long = w.issue.clone();
    long.body = "b".repeat(6000);
    let undo = undo::text(&long, false, true);
    assert_eq!(undo.arguments["body"], json!("b".repeat(6000)));
    let stored: Value = serde_json::from_str(&undo.to_json()).unwrap();
    assert_eq!(
        stored["arguments"]["body"].as_str().unwrap().len(),
        6000,
        "the stored undo is never cut (P11)"
    );
}

#[tokio::test]
async fn milestone_puts_back_the_id_it_had_or_clears_it() {
    let w = world().await;
    let task = w.issue.id.to_string();
    assert_eq!(
        call(&undo::milestone(&w.issue)),
        ("set_milestone", json!({"task": task, "milestone": "none"}))
    );
    let mut placed = w.issue.clone();
    let milestone = Uuid::now_v7();
    placed.milestone_id = Some(milestone);
    assert_eq!(
        call(&undo::milestone(&placed)),
        (
            "set_milestone",
            json!({"task": task, "milestone": milestone.to_string()})
        )
    );
}

#[tokio::test]
async fn assignee_puts_back_me_an_agent_or_nobody() {
    let w = world().await;
    let task = w.issue.id.to_string();
    let mut issue = w.issue.clone();
    issue.assignee_type = None;
    issue.assignee_id = None;
    assert_eq!(
        call(&undo::assignee(&issue)),
        ("set_assignee", json!({"task": task, "assignee": "none"}))
    );
    issue.assignee_type = Some("human".into());
    issue.assignee_id = Some("me".into());
    assert_eq!(
        call(&undo::assignee(&issue)),
        ("set_assignee", json!({"task": task, "assignee": "me"}))
    );
    let agent = Uuid::now_v7().to_string();
    issue.assignee_type = Some("agent".into());
    issue.assignee_id = Some(agent.clone());
    assert_eq!(
        call(&undo::assignee(&issue)),
        ("set_assignee", json!({"task": task, "assignee": agent}))
    );
}

#[tokio::test]
async fn moved_goes_back_to_the_status_it_had_when_the_workflow_declares_it() {
    let w = world().await;
    let before = with_status(&w.issue, IssueStatus::Todo);
    let undo = undo::moved(&w.engine, &before, IssueStatus::Backlog, false)
        .await
        .unwrap()
        .expect("Backlog declares the move back to To do");
    assert_eq!(
        call(&undo),
        (
            "move_task",
            json!({"task": w.issue.id.to_string(), "status": "todo"})
        )
    );
}

#[tokio::test]
async fn moved_offers_nothing_once_a_run_started() {
    let w = world().await;
    let before = with_status(&w.issue, IssueStatus::Todo);
    let undo = undo::moved(&w.engine, &before, IssueStatus::Backlog, true)
        .await
        .unwrap();
    assert!(undo.is_none(), "a run is not put back by a move");
}

#[tokio::test]
async fn moved_offers_nothing_from_done_or_to_done() {
    let w = world().await;
    // In review → Done and Done → In review are both declared.
    let from_done = with_status(&w.issue, IssueStatus::Done);
    let undo = undo::moved(&w.engine, &from_done, IssueStatus::InReview, false)
        .await
        .unwrap();
    assert!(undo.is_none(), "going back to done would be a merge (P12)");
    let to_done = with_status(&w.issue, IssueStatus::InReview);
    let undo = undo::moved(&w.engine, &to_done, IssueStatus::Done, false)
        .await
        .unwrap();
    assert!(undo.is_none(), "a finish is not put back by a move (P17)");
}

#[tokio::test]
async fn moved_offers_nothing_the_workflow_does_not_declare() {
    let w = world().await;
    // In review declares only Done.
    let before = with_status(&w.issue, IssueStatus::InProgress);
    let undo = undo::moved(&w.engine, &before, IssueStatus::InReview, false)
        .await
        .unwrap();
    assert!(undo.is_none());
}

#[test]
fn after_offers_the_other_tool_with_the_same_two_ids() {
    let (task, before) = (Uuid::now_v7(), Uuid::now_v7());
    let ids = json!({"task": task.to_string(), "after": before.to_string()});
    let added = undo::after("add_after", task, before, false, false).unwrap();
    assert_eq!(call(&added), ("remove_after", ids.clone()));
    let removed = undo::after("remove_after", task, before, false, false).unwrap();
    assert_eq!(call(&removed), ("add_after", ids));
}

#[test]
fn after_offers_nothing_for_a_link_that_was_there_or_a_run_it_started() {
    let (task, before) = (Uuid::now_v7(), Uuid::now_v7());
    assert!(
        undo::after("add_after", task, before, true, false).is_none(),
        "Undo would remove a link Lumi did not add (P12)"
    );
    assert!(
        undo::after("remove_after", task, before, false, true).is_none(),
        "putting the link back does not stop the run (P16)"
    );
}

#[test]
fn note_offers_the_opposite_only_when_the_archived_state_changed() {
    let id = Uuid::now_v7();
    let archived = undo::note(id, true, false).unwrap();
    assert_eq!(
        call(&archived),
        (
            "archive_note",
            json!({"id": id.to_string(), "archived": false})
        )
    );
    let restored = undo::note(id, false, true).unwrap();
    assert_eq!(
        call(&restored),
        (
            "archive_note",
            json!({"id": id.to_string(), "archived": true})
        )
    );
    assert!(undo::note(id, true, true).is_none());
    assert!(undo::note(id, false, false).is_none());
}

#[test]
fn an_undo_is_stored_as_its_tool_and_arguments() {
    let id = Uuid::now_v7();
    let undo = undo::note(id, true, false).unwrap();
    let stored: Value = serde_json::from_str(&undo.to_json()).unwrap();
    assert_eq!(
        stored,
        json!({"tool": "archive_note", "arguments": {"id": id.to_string(), "archived": false}})
    );
}

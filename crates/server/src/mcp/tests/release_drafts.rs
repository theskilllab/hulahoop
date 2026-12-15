//! The person tools of a release draft do what their GraphQL twins do, with
//! the same refusals: `read_release`, `draft_release`, `update_release`,
//! `delete_release`, and `list_releases` with `drafts`. The three that change
//! a draft are asked-only, and no tool publishes.

use crate::mcp::effects::ASKED_ONLY;
use crate::mcp::lumi_caller::{LumiAsk, Origin};
use crate::mcp::tools::{self, Kind};
use crate::mcp::{run_call, Caller, Touched};
use crate::release_drafts::tests::{commit, world, World};
use serde_json::{json, Value};
use uuid::Uuid;

async fn call(w: &World, caller: &Caller, tool: &str, arguments: Value) -> Result<Value, String> {
    let found =
        tools::find(Kind::Person, tool, false).unwrap_or_else(|| panic!("{tool} is a person tool"));
    let args = tools::validate(found, Some(&arguments)).unwrap_or_else(|e| panic!("{tool}: {e:#}"));
    run_call(&w.engine, caller, tool, &args, &mut Touched::default())
        .await
        .map_err(|error| format!("{error:#}"))
}

fn person(w: &World) -> Caller {
    Caller::Person { user: w.user }
}

fn lumi(w: &World, origin: Origin) -> Caller {
    Caller::Lumi {
        user: w.user,
        ask: LumiAsk {
            job: Uuid::now_v7(),
            workspace: w.workspace,
            origin,
        },
    }
}

fn drafted(w: &World, version: &str, extra: Value) -> Value {
    let mut arguments = json!({
        "milestone": w.milestone.to_string(),
        "repository": w.app.to_string(),
        "version": version,
        "target": "main",
    });
    for (key, value) in extra.as_object().unwrap() {
        arguments[key] = value.clone();
    }
    arguments
}

/// `read_release` is `release(id)` in snake case, the status in lower case
/// and each task as key, title, pull request number and mark.
fn assert_same_release(tool: &Value, app: &Value) {
    for (snake, camel) in [
        ("id", "id"),
        ("milestone_id", "milestoneId"),
        ("version", "version"),
        ("name", "name"),
        ("target", "target"),
        ("target_commit", "targetCommit"),
        ("notes", "notes"),
        ("notes_edited", "notesEdited"),
        ("prerelease", "prerelease"),
        ("tasks_problem", "tasksProblem"),
        ("publish_error", "publishError"),
        ("publish_unanswered", "publishUnanswered"),
        ("github_url", "githubUrl"),
    ] {
        assert_eq!(tool[snake], app[camel], "{snake}");
    }
    assert_eq!(
        tool["status"],
        app["status"].as_str().unwrap().to_lowercase()
    );
    for (snake, camel) in [
        ("published_at", "publishedAt"),
        ("created_at", "createdAt"),
        ("updated_at", "updatedAt"),
    ] {
        assert_eq!(tool[snake].is_null(), app[camel].is_null(), "{snake}");
    }
    let tasks: Vec<Value> = app["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|task| json!({ "key": task["issue"]["key"], "title": task["issue"]["title"], "pr": task["prNumber"], "left_out": task["leftOut"] }))
        .collect();
    assert_eq!(tool["tasks"], json!(tasks));
}

#[tokio::test]
async fn a_draft_is_drafted_read_changed_and_deleted_through_the_tools() {
    let w = world().await;
    let me = person(&w);
    let answer = call(
        &w,
        &me,
        "draft_release",
        drafted(
            &w,
            "v0.2.0",
            json!({ "name": "Spring", "left_out": [{ "task": "BAL-2" }] }),
        ),
    )
    .await
    .unwrap();
    let id = answer["id"].clone();
    let app = w.read(&id).await;
    assert_eq!(app["name"], "Spring");
    assert_eq!(app["targetCommit"], commit(8));
    assert_eq!(app["notes"], "- Fix login");
    let read = call(&w, &me, "read_release", json!({ "release": id }))
        .await
        .unwrap();
    assert_same_release(&read, &app);
    assert_eq!(
        read["tasks"][0],
        json!({ "key": "BAL-2", "title": "Add search", "pr": 11, "left_out": true })
    );

    let notes = "Search and login.";
    call(
        &w,
        &me,
        "update_release",
        json!({ "release": id, "notes": notes, "left_out": [], "prerelease": true, "name": "" }),
    )
    .await
    .unwrap();
    let app = w.read(&id).await;
    assert_eq!(app["notes"], notes);
    assert_eq!(app["notesEdited"], true);
    assert_eq!(app["prerelease"], true);
    assert_eq!(app["name"], Value::Null);
    assert_eq!(app["tasks"][0]["leftOut"], false);
    assert_same_release(
        &call(&w, &me, "read_release", json!({ "release": id }))
            .await
            .unwrap(),
        &app,
    );

    w.move_main(commit(7));
    call(
        &w,
        &me,
        "update_release",
        json!({ "release": id, "target": "main" }),
    )
    .await
    .unwrap();
    assert_eq!(w.read(&id).await["targetCommit"], commit(7));

    call(&w, &me, "delete_release", json!({ "release": id }))
        .await
        .unwrap();
    assert_eq!(w.read(&id).await, Value::Null);
    assert_eq!(
        call(&w, &me, "read_release", json!({ "release": id }))
            .await
            .unwrap_err(),
        "no such release"
    );
    let fake = w.fake.lock().unwrap();
    assert!(
        fake.seen.iter().all(|(method, _)| method == "GET"),
        "{:?}",
        fake.seen
    );
}

#[tokio::test]
async fn the_tools_refuse_what_graphql_refuses_with_the_same_sentence() {
    let w = world().await;
    let me = person(&w);
    let tag = call(&w, &me, "draft_release", drafted(&w, "v0.1.0", json!({})))
        .await
        .unwrap_err();
    assert_eq!(
        tag,
        w.create(w.new_release("v0.1.0", json!({})))
            .await
            .unwrap_err()
    );
    let target = call(
        &w,
        &me,
        "draft_release",
        drafted(&w, "v0.2.0", json!({ "target": "nope" })),
    )
    .await
    .unwrap_err();
    assert_eq!(
        target,
        "GitHub knows no branch or commit `nope` in acme/app"
    );
    let remote = call(
        &w,
        &me,
        "draft_release",
        drafted(&w, "v0.2.0", json!({ "repository": w.local.to_string() })),
    )
    .await
    .unwrap_err();
    assert_eq!(
        remote,
        "local has no GitHub remote, so a release cannot be published from it"
    );

    let id = call(&w, &me, "draft_release", drafted(&w, "v0.2.0", json!({})))
        .await
        .unwrap()["id"]
        .clone();
    let twice = call(&w, &me, "draft_release", drafted(&w, "v0.2.0", json!({})))
        .await
        .unwrap_err();
    assert_eq!(twice, "acme/app already has a release v0.2.0");
    w.set_column(&id, "published_at", Some("2026-12-14T10:00:00Z"))
        .await;
    let published = "a published release cannot be changed";
    assert_eq!(
        call(
            &w,
            &me,
            "update_release",
            json!({ "release": id, "name": "x" })
        )
        .await
        .unwrap_err(),
        published
    );
    assert_eq!(
        call(&w, &me, "delete_release", json!({ "release": id }))
            .await
            .unwrap_err(),
        published
    );
    let read = call(&w, &me, "read_release", json!({ "release": id }))
        .await
        .unwrap();
    assert_eq!(read["status"], "published");
    let unknown = json!(Uuid::now_v7().to_string());
    assert_eq!(
        call(&w, &me, "delete_release", json!({ "release": unknown }))
            .await
            .unwrap_err(),
        "no such release"
    );
}

#[tokio::test]
async fn list_releases_lists_the_drafts_of_the_repository_when_asked() {
    let w = world().await;
    let me = person(&w);
    call(&w, &me, "draft_release", drafted(&w, "v0.2.0", json!({})))
        .await
        .unwrap();
    call(
        &w,
        &me,
        "draft_release",
        drafted(&w, "v0.3.0-rc1", json!({ "name": "Next" })),
    )
    .await
    .unwrap();
    call(
        &w,
        &me,
        "draft_release",
        drafted(&w, "v9.0.0", json!({ "repository": w.web.to_string() })),
    )
    .await
    .unwrap();

    let without = call(
        &w,
        &me,
        "list_releases",
        json!({ "repository": w.app.to_string() }),
    )
    .await
    .unwrap();
    assert!(
        without.get("drafts").is_none(),
        "drafts are listed only when asked: {without}"
    );
    assert_eq!(without["releases"][0]["tag"], "v0.1.0");

    let listed = call(
        &w,
        &me,
        "list_releases",
        json!({ "repository": w.app.to_string(), "drafts": true }),
    )
    .await
    .unwrap();
    assert_eq!(listed["releases"], without["releases"]);
    let app = w.list().await;
    let expected: Vec<Value> = app
        .as_array()
        .unwrap()
        .iter()
        .filter(|release| release["repo"]["name"] == "app")
        .map(|release| {
            json!({
                "id": release["id"],
                "version": release["version"],
                "name": release["name"],
                "milestone": release["milestoneId"],
                "status": "draft",
                "prerelease": release["prerelease"],
                "target": release["target"],
                "target_commit": release["targetCommit"],
            })
        })
        .collect();
    assert_eq!(expected.len(), 2);
    assert_eq!(
        listed["drafts"],
        json!(expected),
        "newest first, this repository's only"
    );
}

#[tokio::test]
async fn the_changing_tools_are_asked_only_and_no_tool_publishes() {
    let w = world().await;
    let id = call(
        &w,
        &person(&w),
        "draft_release",
        drafted(&w, "v0.2.0", json!({})),
    )
    .await
    .unwrap()["id"]
        .clone();
    let routine = lumi(&w, Origin::Routine);
    for (tool, arguments) in [
        ("draft_release", drafted(&w, "v0.3.0", json!({}))),
        ("update_release", json!({ "release": id, "name": "x" })),
        ("delete_release", json!({ "release": id })),
    ] {
        assert_eq!(
            call(&w, &routine, tool, arguments).await.unwrap_err(),
            ASKED_ONLY,
            "{tool}"
        );
    }
    assert_eq!(w.list().await.as_array().unwrap().len(), 1);
    assert_eq!(w.read(&id).await["name"], Value::Null);
    call(&w, &routine, "read_release", json!({ "release": id }))
        .await
        .unwrap();

    let asked = lumi(&w, Origin::Conversation);
    call(
        &w,
        &asked,
        "update_release",
        json!({ "release": id, "name": "Spring" }),
    )
    .await
    .unwrap();
    assert_eq!(w.read(&id).await["name"], "Spring");

    for kind in [Kind::Person, Kind::Run] {
        for choosing in [false, true] {
            for tool in tools::listed(kind, choosing) {
                let name = tool["name"].as_str().unwrap();
                assert!(!name.contains("publish"), "{name} is offered");
            }
        }
    }
}

#[tokio::test]
async fn read_release_carries_the_ci_line_and_access_and_the_changing_tools_do_not() {
    let w = world().await;
    let me = person(&w);
    w.fake.lock().unwrap().check_runs = vec![
        json!({ "name": "lint", "status": "completed", "conclusion": "success" }),
        json!({ "name": "unit tests", "status": "completed", "conclusion": "failure" }),
    ];
    let drafted = call(&w, &me, "draft_release", drafted(&w, "v0.2.0", json!({})))
        .await
        .unwrap();
    let id = drafted["id"].clone();
    let updated = call(
        &w,
        &me,
        "update_release",
        json!({ "release": id, "name": "Spring" }),
    )
    .await
    .unwrap();
    for answer in [&drafted, &updated] {
        assert!(answer.get("ci").is_none(), "{answer}");
        assert!(answer.get("access").is_none(), "{answer}");
    }
    assert_eq!(w.check_run_reads(), 0);

    let read = call(&w, &me, "read_release", json!({ "release": id }))
        .await
        .unwrap();
    assert_eq!(
        read["ci"],
        json!({ "state": "failing", "failed_check": "unit tests", "problem": null })
    );
    assert_eq!(
        read["access"],
        json!({ "can_publish": false, "missing": "GitHub connection", "problem": null })
    );

    w.connect_app().await;
    w.fake.lock().unwrap().installation = Some(json!({ "contents": "write" }));
    let read = call(&w, &me, "read_release", json!({ "release": id }))
        .await
        .unwrap();
    assert_eq!(
        read["access"],
        json!({ "can_publish": true, "missing": null, "problem": null })
    );

    w.fake.lock().unwrap().installation_down = true;
    let read = call(&w, &me, "read_release", json!({ "release": id }))
        .await
        .unwrap();
    assert_eq!(read["access"]["can_publish"], false);
    assert_eq!(read["access"]["missing"], Value::Null);
    assert!(read["access"]["problem"]
        .as_str()
        .is_some_and(|p| !p.is_empty()));
    assert_eq!(read["version"], "v0.2.0");
}

#[tokio::test]
async fn no_release_tool_mints_a_token_or_posts_a_release_where_publishing_is_possible() {
    let w = world().await;
    w.connect_publisher().await;
    let me = person(&w);
    let id = call(&w, &me, "draft_release", drafted(&w, "v0.2.0", json!({})))
        .await
        .unwrap()["id"]
        .clone();
    let repository = json!({ "repository": w.app.to_string() });
    for (tool, arguments) in [
        ("read_release", json!({ "release": id })),
        (
            "list_releases",
            json!({ "repository": w.app.to_string(), "drafts": true }),
        ),
        ("preview_release", repository.clone()),
        ("update_release", json!({ "release": id, "name": "Spring" })),
        ("write_release_notes", repository),
        ("draft_release", drafted(&w, "v0.3.0", json!({}))),
    ] {
        call(&w, &me, tool, arguments)
            .await
            .unwrap_or_else(|e| panic!("{tool}: {e}"));
    }
    assert_eq!(w.read(&id).await["status"], "DRAFT");
    {
        let fake = w.fake.lock().unwrap();
        assert!(fake.posts.is_empty(), "{:?}", fake.posts);
        assert!(fake.token_requests.is_empty(), "{:?}", fake.token_requests);
    }

    call(&w, &me, "delete_release", json!({ "release": id }))
        .await
        .unwrap();
    assert!(w.posts().is_empty());
}

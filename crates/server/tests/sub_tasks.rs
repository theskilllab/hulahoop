//! Acceptance tests for "Sub-tasks on the server: a task is part of a parent,
//! in an order, and a person can link and reorder them" (see the task's plan).
//!
//! The contract these tests fix:
//! - `issue_links` holds `part_of` ("issue_id is a sub-task of linked_id", at
//!   most one per task, with a position) and `after` ("issue_id comes after
//!   linked_id").
//! - GraphQL: `Issue.parent`, `subTasks` (in order), `comesAfter`,
//!   `followedBy`; `issues(topLevel: true)`; the mutations `createSubTask`,
//!   `linkSubTask` (`SubTaskLinked { issue movedFrom }`), `detachSubTask`,
//!   `reorderSubTasks` (the whole order), `addAfterLink`, `removeAfterLink`.
//! - MCP person tools `create_sub_task`, `link_sub_task`, `detach_sub_task`,
//!   `reorder_sub_tasks`, `add_after`, `remove_after`; `read_task` gains
//!   `part_of`, `sub_tasks`, `comes_after` and `followed_by`.
//! - Each refusal carries the exact message the plan gives.

use async_graphql::Request;
use chrono::Utc;
use hulahoop_server::api::ApiState;
use hulahoop_server::auth::CurrentUser;
use hulahoop_server::db::Db;
use hulahoop_server::engine::Engine;
use hulahoop_server::services::{MemberService, MilestoneService};
use hulahoop_server::tasks::NewIssue;
use hulahoop_server::{auth, gql};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::{env, fs};
use tokio::net::TcpListener;
use uuid::Uuid;

const SERVER_TOKEN: &str = "server-token-for-tests";

struct Fixture {
    base: String,
    engine: Arc<Engine>,
    http: reqwest::Client,
    dir: PathBuf,
    workspace: Uuid,
    /// Project "Shop", prefix `SHP`.
    shop: Uuid,
    /// A milestone of Shop.
    milestone: Uuid,
    /// A task in another workspace, `ELS-1`.
    elsewhere: Uuid,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

async fn fixture() -> Fixture {
    let dir = env::temp_dir().join(format!("hulahoop-sub-tasks-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let now = Utc::now();
    let shop = Uuid::now_v7();
    sqlx::query(
        "insert into projects (id, workspace_id, name, prefix, created_at) values (?,?,'Shop','SHP',?)",
    )
    .bind(shop)
    .bind(workspace)
    .bind(now)
    .execute(&db.pool)
    .await
    .unwrap();
    let other = Uuid::now_v7();
    sqlx::query("insert into workspaces (id, name, slug, default_prefix, created_at) values (?, 'Elsewhere', 'elsewhere', 'ELS', ?)")
        .bind(other).bind(now)
        .execute(&db.pool).await.unwrap();
    // The machine account is a member of both workspaces, so the cross-workspace
    // refusals below are the engine's, not the membership guard's.
    let machine = db.local_user_id().await.unwrap();
    MemberService::new(&db)
        .add_owner(other, machine)
        .await
        .unwrap();
    let elsewhere = Uuid::now_v7();
    sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, status, created_at, updated_at) values (?,?,'ELS-1',1,'Far away','backlog',?,?)")
        .bind(elsewhere).bind(other).bind(now).bind(now)
        .execute(&db.pool).await.unwrap();
    let engine = Arc::new(Engine::new(db));
    let milestone = MilestoneService::new(&engine.db)
        .create(workspace, Some(shop), "Spring".into(), String::new(), None)
        .await
        .unwrap()
        .id;
    let state = Arc::new(ApiState {
        engine: engine.clone(),
        token: SERVER_TOKEN.into(),
        runner_id_default: "runner-test".into(),
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = hulahoop_server::router(state);
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Fixture {
        base,
        engine,
        http: reqwest::Client::new(),
        dir,
        workspace,
        shop,
        milestone,
        elsewhere,
    }
}

impl Fixture {
    /// A task of Shop with no milestone and the default priority.
    async fn file(&self, title: &str) -> (Uuid, String) {
        let issue = self
            .engine
            .create_issue(NewIssue {
                workspace_id: Some(self.workspace),
                project_id: Some(self.shop),
                title: title.into(),
                ..NewIssue::default()
            })
            .await
            .unwrap();
        (issue.id, issue.issue_key)
    }

    async fn gql(&self, query: String) -> Result<Value, String> {
        let owner = self.engine.db.local_user_id().await.unwrap();
        let request = Request::new(query).data(CurrentUser { id: owner });
        let response = gql::build_schema(self.engine.clone())
            .execute(request)
            .await;
        if let Some(e) = response.errors.first() {
            return Err(e.message.clone());
        }
        Ok(response.data.into_json().unwrap())
    }

    async fn gql_ok(&self, query: String) -> Value {
        self.gql(query.clone())
            .await
            .unwrap_or_else(|e| panic!("{query} failed: {e}"))
    }

    async fn refusal(&self, query: String) -> String {
        match self.gql(query.clone()).await {
            Ok(data) => panic!("{query} should be refused, got {data}"),
            Err(message) => message,
        }
    }

    /// The keys of `task`'s sub-tasks through GraphQL, in order.
    async fn sub_tasks(&self, task: Uuid) -> Vec<String> {
        let data = self
            .gql_ok(format!(
                r#"{{ issue(id: "{task}") {{ subTasks {{ key }} }} }}"#
            ))
            .await;
        data["issue"]["subTasks"]
            .as_array()
            .unwrap_or_else(|| panic!("no subTasks: {data}"))
            .iter()
            .map(|t| t["key"].as_str().unwrap().to_string())
            .collect()
    }

    async fn parent_key(&self, task: Uuid) -> Value {
        let data = self
            .gql_ok(format!(
                r#"{{ issue(id: "{task}") {{ parent {{ key }} }} }}"#
            ))
            .await;
        data["issue"]["parent"]["key"].clone()
    }

    async fn link(&self, parent: Uuid, child: Uuid) -> Value {
        self.gql_ok(format!(
            r#"mutation {{ linkSubTask(parentId: "{parent}", issueId: "{child}") {{ issue {{ key }} movedFrom {{ key }} }} }}"#
        ))
        .await["linkSubTask"]
            .clone()
    }

    async fn reorder(&self, parent: Uuid, order: &[Uuid]) -> Result<Value, String> {
        let ids: Vec<String> = order.iter().map(|id| format!("\"{id}\"")).collect();
        self.gql(format!(
            r#"mutation {{ reorderSubTasks(parentId: "{parent}", issueIds: [{}]) {{ key }} }}"#,
            ids.join(", ")
        ))
        .await
    }

    async fn person_token(&self) -> String {
        let owner = self.engine.db.local_user_id().await.unwrap();
        auth::create_api_token(&self.engine.db, owner, "mcp")
            .await
            .unwrap()
            .1
    }

    /// `tools/call`: `Ok(json of the text block)` or `Err(the refusal's text)`.
    async fn call(&self, bearer: &str, tool: &str, arguments: Value) -> Result<Value, String> {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                          "params": {"name": tool, "arguments": arguments}});
        let res = self
            .http
            .post(format!("{}/mcp", self.base))
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .bearer_auth(bearer)
            .body(body.to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
        let body: Value = res.json().await.unwrap();
        if body["error"].is_object() {
            return Err(body["error"]["message"].as_str().unwrap_or_default().into());
        }
        let result = &body["result"];
        let text = result["content"][0]["text"].as_str().unwrap_or_default();
        if result["isError"] == true {
            return Err(text.into());
        }
        Ok(serde_json::from_str(text).unwrap_or_else(|_| panic!("{tool}: not JSON: {text}")))
    }

    async fn ok(&self, bearer: &str, tool: &str, arguments: Value) -> Value {
        self.call(bearer, tool, arguments.clone())
            .await
            .unwrap_or_else(|refusal| panic!("{tool} {arguments} was refused: {refusal}"))
    }
}

fn keys(value: &Value) -> Vec<String> {
    value
        .as_array()
        .unwrap_or_else(|| panic!("not a list: {value}"))
        .iter()
        .map(|v| {
            v.as_str()
                .or_else(|| v["key"].as_str())
                .unwrap_or_else(|| panic!("no key in {v}"))
                .to_string()
        })
        .collect()
}

// --- 1. A sub-task from a title ---------------------------------------------------------

#[tokio::test]
async fn a_sub_task_made_from_a_title_takes_the_parents_project_priority_and_milestone_and_goes_last(
) {
    let f = fixture().await;
    let (parent, _) = f.file("Checkout").await;
    sqlx::query("update issues set priority = 'high', milestone_id = ? where id = ?")
        .bind(f.milestone)
        .bind(parent)
        .execute(&f.engine.db.pool)
        .await
        .unwrap();
    let (first, first_key) = f.file("Basket").await;
    f.link(parent, first).await;

    let data = f
        .gql_ok(format!(
            r#"mutation {{ createSubTask(parentId: "{parent}", title: "  Payment form  ") {{
                 id key title projectId milestoneId priority workspaceId parent {{ id }} }} }}"#
        ))
        .await;
    let made = &data["createSubTask"];
    assert_eq!(made["title"], "Payment form", "{made}");
    assert_eq!(made["projectId"], json!(f.shop.to_string()), "{made}");
    assert_eq!(
        made["milestoneId"],
        json!(f.milestone.to_string()),
        "{made}"
    );
    assert_eq!(made["priority"], "high", "{made}");
    assert_eq!(
        made["workspaceId"],
        json!(f.workspace.to_string()),
        "{made}"
    );
    assert_eq!(made["parent"]["id"], json!(parent.to_string()), "{made}");
    let key = made["key"].as_str().unwrap().to_string();
    assert_eq!(
        f.sub_tasks(parent).await,
        vec![first_key, key],
        "last in the order"
    );
    let _ = first;
}

// --- 2. Link, reorder, detach -----------------------------------------------------------

#[tokio::test]
async fn linked_sub_tasks_are_reordered_and_detached_and_read_back_in_the_same_order() {
    let f = fixture().await;
    let (parent, parent_key) = f.file("Checkout").await;
    let (a, ak) = f.file("Basket").await;
    let (b, bk) = f.file("Payment").await;
    let (c, ck) = f.file("Receipt").await;
    for child in [a, b, c] {
        let linked = f.link(parent, child).await;
        assert!(linked["movedFrom"].is_null(), "{linked}");
    }
    assert_eq!(
        f.sub_tasks(parent).await,
        vec![ak.clone(), bk.clone(), ck.clone()]
    );
    assert_eq!(f.parent_key(a).await, json!(parent_key));

    f.reorder(parent, &[c, a, b]).await.unwrap();
    let order = vec![ck.clone(), ak.clone(), bk.clone()];
    assert_eq!(f.sub_tasks(parent).await, order);
    assert_eq!(f.sub_tasks(parent).await, order, "the same when read again");

    let detached = f
        .gql_ok(format!(
            r#"mutation {{ detachSubTask(issueId: "{a}") {{ key parent {{ key }} }} }}"#
        ))
        .await;
    assert_eq!(detached["detachSubTask"]["key"], json!(ak));
    assert!(detached["detachSubTask"]["parent"].is_null(), "{detached}");
    assert_eq!(f.sub_tasks(parent).await, vec![ck.clone(), bk.clone()]);

    let person = f.person_token().await;
    let read = f
        .ok(&person, "read_task", json!({"task": parent_key}))
        .await;
    assert_eq!(
        keys(&read["sub_tasks"]),
        vec![ck.clone(), bk.clone()],
        "{read}"
    );
    assert_eq!(read["sub_tasks"][0]["title"], "Receipt", "{read}");
    assert_eq!(read["sub_tasks"][0]["id"], json!(c.to_string()), "{read}");
    assert!(read["sub_tasks"][0]["status"].is_string(), "{read}");
    assert!(read["part_of"].is_null(), "{read}");
    let child = f.ok(&person, "read_task", json!({"task": bk})).await;
    assert_eq!(child["part_of"], json!(parent_key), "{child}");
}

/// The panel and the list show each sub-task's status and assignee.
#[tokio::test]
async fn sub_tasks_carry_their_status_and_assignee() {
    let f = fixture().await;
    let (parent, _) = f.file("Checkout").await;
    let (child, _) = f.file("Basket").await;
    f.link(parent, child).await;
    let data = f
        .gql_ok(format!(
            r#"{{ issue(id: "{parent}") {{ subTasks {{ key status assignee {{ name }} }} }} }}"#
        ))
        .await;
    assert_eq!(data["issue"]["subTasks"][0]["status"], "backlog", "{data}");
    assert!(
        data["issue"]["subTasks"][0].get("assignee").is_some(),
        "{data}"
    );
}

// --- 3. Linking moves -------------------------------------------------------------------

#[tokio::test]
async fn linking_a_task_that_has_another_parent_moves_it_and_says_from_where() {
    let f = fixture().await;
    let (old, old_key) = f.file("Old parent").await;
    let (new, _) = f.file("New parent").await;
    let (stay, stay_key) = f.file("Already under the new one").await;
    let (child, child_key) = f.file("Moving").await;
    f.link(old, child).await;
    f.link(new, stay).await;

    let linked = f.link(new, child).await;
    assert_eq!(linked["issue"]["key"], json!(child_key), "{linked}");
    assert_eq!(linked["movedFrom"]["key"], json!(old_key), "{linked}");
    assert!(f.sub_tasks(old).await.is_empty());
    assert_eq!(f.sub_tasks(new).await, vec![stay_key, child_key.clone()]);

    let again = f.link(new, child).await;
    assert!(
        again["movedFrom"].is_null(),
        "same parent: no move: {again}"
    );
    assert_eq!(f.sub_tasks(new).await.len(), 2);
}

// --- 4. Refusals ------------------------------------------------------------------------

#[tokio::test]
async fn each_sub_task_refusal_gives_its_reason() {
    let f = fixture().await;
    let (top, top_key) = f.file("Top").await;
    let (sub, sub_key) = f.file("Sub").await;
    let (loose, loose_key) = f.file("Loose").await;
    let (other, other_key) = f.file("Another parent").await;
    f.link(top, sub).await;

    let empty = f
        .refusal(format!(
            r#"mutation {{ createSubTask(parentId: "{top}", title: "   ") {{ id }} }}"#
        ))
        .await;
    assert_eq!(empty, "a task needs a title");

    let itself = f
        .refusal(format!(
            r#"mutation {{ linkSubTask(parentId: "{loose}", issueId: "{loose}") {{ movedFrom {{ key }} }} }}"#
        ))
        .await;
    assert_eq!(itself, "a task cannot be part of itself");

    let far = f
        .refusal(format!(
            r#"mutation {{ linkSubTask(parentId: "{top}", issueId: "{}") {{ movedFrom {{ key }} }} }}"#,
            f.elsewhere
        ))
        .await;
    assert!(
        far == format!("ELS-1 is in another workspace than {top_key}")
            || far == format!("{top_key} is in another workspace than ELS-1"),
        "{far}"
    );

    let deep = format!("{sub_key} is a sub-task of {top_key}; a sub-task cannot have sub-tasks");
    let under_sub = f
        .refusal(format!(
            r#"mutation {{ linkSubTask(parentId: "{sub}", issueId: "{loose}") {{ movedFrom {{ key }} }} }}"#
        ))
        .await;
    assert_eq!(under_sub, deep);
    let made_under_sub = f
        .refusal(format!(
            r#"mutation {{ createSubTask(parentId: "{sub}", title: "Deeper") {{ id }} }}"#
        ))
        .await;
    assert_eq!(made_under_sub, deep);

    let parent_down = f
        .refusal(format!(
            r#"mutation {{ linkSubTask(parentId: "{other}", issueId: "{top}") {{ movedFrom {{ key }} }} }}"#
        ))
        .await;
    assert_eq!(
        parent_down,
        format!("{top_key} has sub-tasks; a task with sub-tasks cannot become a sub-task")
    );

    let not_sub = f
        .refusal(format!(
            r#"mutation {{ detachSubTask(issueId: "{loose}") {{ key }} }}"#
        ))
        .await;
    assert_eq!(not_sub, format!("{loose_key} is not a sub-task"));

    let order = format!("the order must name each sub-task of {top_key} exactly once");
    assert_eq!(
        f.reorder(top, &[]).await.unwrap_err(),
        order,
        "a missing one"
    );
    assert_eq!(
        f.reorder(top, &[sub, loose]).await.unwrap_err(),
        order,
        "a stranger"
    );
    assert_eq!(
        f.reorder(top, &[sub, sub]).await.unwrap_err(),
        order,
        "a repeat"
    );

    assert_eq!(f.sub_tasks(top).await, vec![sub_key], "nothing changed");
    assert!(f.sub_tasks(other).await.is_empty());
    assert!(f.parent_key(loose).await.is_null());
    let _ = other_key;
}

// --- 5. `after` links -------------------------------------------------------------------

#[tokio::test]
async fn after_links_are_added_and_removed_and_a_circle_is_refused() {
    let f = fixture().await;
    let (a, ak) = f.file("A").await;
    let (b, bk) = f.file("B").await;
    let (c, ck) = f.file("C").await;
    let add = |issue: Uuid, after: Uuid| {
        format!(
            r#"mutation {{ addAfterLink(issueId: "{issue}", afterId: "{after}") {{ key comesAfter {{ key }} }} }}"#
        )
    };
    let remove = |issue: Uuid, after: Uuid| {
        format!(
            r#"mutation {{ removeAfterLink(issueId: "{issue}", afterId: "{after}") {{ key comesAfter {{ key }} }} }}"#
        )
    };
    let links = |task: Uuid| {
        format!(r#"{{ issue(id: "{task}") {{ comesAfter {{ key }} followedBy {{ key }} }} }}"#)
    };

    let added = f.gql_ok(add(a, b)).await;
    assert_eq!(keys(&added["addAfterLink"]["comesAfter"]), vec![bk.clone()]);
    f.gql_ok(add(a, b)).await;
    f.gql_ok(add(b, c)).await;
    let read = f.gql_ok(links(b)).await;
    assert_eq!(
        keys(&read["issue"]["comesAfter"]),
        vec![ck.clone()],
        "{read}"
    );
    assert_eq!(
        keys(&read["issue"]["followedBy"]),
        vec![ak.clone()],
        "{read}"
    );

    assert_eq!(
        f.refusal(add(c, a)).await,
        format!("{ck} cannot come after {ak}: {ak} already comes after {ck}")
    );
    assert_eq!(
        f.refusal(add(a, a)).await,
        "a task cannot come after itself"
    );
    let far = f.refusal(add(a, f.elsewhere)).await;
    assert!(
        far == format!("{ak} is in another workspace than ELS-1")
            || far == format!("ELS-1 is in another workspace than {ak}"),
        "{far}"
    );

    let removed = f.gql_ok(remove(a, b)).await;
    assert_eq!(removed["removeAfterLink"]["comesAfter"], json!([]));
    let read = f.gql_ok(links(b)).await;
    assert_eq!(read["issue"]["followedBy"], json!([]), "{read}");
    assert_eq!(
        f.refusal(remove(a, b)).await,
        format!("{ak} does not come after {bk}")
    );
    f.gql_ok(add(c, a)).await;
    let read = f.gql_ok(links(c)).await;
    assert_eq!(
        keys(&read["issue"]["comesAfter"]),
        vec![ak],
        "no circle now"
    );
}

// --- 6. The person tools ----------------------------------------------------------------

#[tokio::test]
async fn the_person_tools_make_link_reorder_and_detach_sub_tasks_and_after_links() {
    let f = fixture().await;
    let person = f.person_token().await;
    let (_, parent_key) = f.file("Checkout").await;
    let (_, old_key) = f.file("Old parent").await;
    let (_, loose_key) = f.file("Basket").await;

    let made = f
        .ok(
            &person,
            "create_sub_task",
            json!({"task": parent_key, "title": "Payment"}),
        )
        .await;
    assert_eq!(made["part_of"], json!(parent_key), "{made}");
    assert!(
        made["id"].is_string() && made["status"].is_string(),
        "{made}"
    );
    let made_key = made["key"].as_str().unwrap().to_string();

    f.ok(
        &person,
        "link_sub_task",
        json!({"task": old_key, "sub_task": loose_key}),
    )
    .await;
    let linked = f
        .ok(
            &person,
            "link_sub_task",
            json!({"task": parent_key, "sub_task": loose_key}),
        )
        .await;
    assert_eq!(linked["key"], json!(loose_key), "{linked}");
    assert_eq!(linked["part_of"], json!(parent_key), "{linked}");
    assert_eq!(linked["moved_from"], json!(old_key), "{linked}");

    let reordered = f
        .ok(
            &person,
            "reorder_sub_tasks",
            json!({"task": parent_key, "sub_tasks": [{"task": loose_key}, {"task": made_key}]}),
        )
        .await;
    assert_eq!(reordered["key"], json!(parent_key));
    assert_eq!(
        keys(&reordered["sub_tasks"]),
        vec![loose_key.clone(), made_key.clone()]
    );

    let detached = f
        .ok(&person, "detach_sub_task", json!({"task": made_key}))
        .await;
    assert_eq!(detached["key"], json!(made_key));
    assert_eq!(detached["was_part_of"], json!(parent_key));

    let after = f
        .ok(
            &person,
            "add_after",
            json!({"task": made_key, "after": loose_key}),
        )
        .await;
    assert_eq!(after["key"], json!(made_key));
    assert_eq!(keys(&after["comes_after"]), vec![loose_key.clone()]);
    let read = f.ok(&person, "read_task", json!({"task": loose_key})).await;
    assert_eq!(keys(&read["followed_by"]), vec![made_key.clone()], "{read}");
    let circle = f
        .call(
            &person,
            "add_after",
            json!({"task": loose_key, "after": made_key}),
        )
        .await
        .unwrap_err();
    assert_eq!(
        circle,
        format!(
            "{loose_key} cannot come after {made_key}: {made_key} already comes after {loose_key}"
        )
    );
    let removed = f
        .ok(
            &person,
            "remove_after",
            json!({"task": made_key, "after": loose_key}),
        )
        .await;
    assert_eq!(removed["comes_after"], json!([]));
    let refused = f
        .call(&person, "detach_sub_task", json!({"task": made_key}))
        .await
        .unwrap_err();
    assert_eq!(refused, format!("{made_key} is not a sub-task"));
}

// --- 9. Top-level tasks only ------------------------------------------------------------

#[tokio::test]
async fn top_level_lists_parents_and_loose_tasks_and_no_sub_task() {
    let f = fixture().await;
    let (parent, parent_key) = f.file("Checkout").await;
    let (child, child_key) = f.file("Basket").await;
    let (_, loose_key) = f.file("Loose").await;
    f.link(parent, child).await;
    let list = |top: &str| {
        format!(
            r#"{{ issues(workspaceId: "{}"{top}) {{ key }} }}"#,
            f.workspace
        )
    };
    let mut top = keys(&f.gql_ok(list(", topLevel: true")).await["issues"]);
    top.sort();
    let mut expected = vec![parent_key.clone(), loose_key.clone()];
    expected.sort();
    assert_eq!(top, expected, "no sub-task among the top-level tasks");
    let mut all = keys(&f.gql_ok(list("")).await["issues"]);
    all.sort();
    let mut every = vec![parent_key, child_key, loose_key];
    every.sort();
    assert_eq!(all, every, "without the argument the list is as before");
}

// --- A hand-made split has no merge order (D8) ------------------------------------------

#[tokio::test]
async fn a_parent_with_sub_tasks_and_no_after_link_shows_no_merge_order() {
    let f = fixture().await;
    let (parent, _) = f.file("Checkout").await;
    let (a, _) = f.file("Basket").await;
    let (b, _) = f.file("Payment").await;
    f.link(parent, a).await;
    f.link(parent, b).await;
    for task in [parent, a, b] {
        let data = f
            .gql_ok(format!(
                r#"{{ issue(id: "{task}") {{ mergeOrder siblings {{ key }} }} }}"#
            ))
            .await;
        assert!(data["issue"]["mergeOrder"].is_null(), "{data}");
        assert_eq!(data["issue"]["siblings"], json!([]), "{data}");
    }
}

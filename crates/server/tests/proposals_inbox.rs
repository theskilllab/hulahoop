//! Backend acceptance tests for proposed tasks in the Inbox (HUL-38): the app
//! lists a workspace's open proposals, and accepts or dismisses one or many,
//! through GraphQL and the same engine methods the MCP tools call.

use chrono::Utc;
use hulahoop_server::auth::CurrentUser;
use hulahoop_server::db::Db;
use hulahoop_server::engine::Engine;
use hulahoop_server::gql::build_schema;
use hulahoop_server::services::task_proposals::NewTaskProposal;
use hulahoop_server::services::TaskProposalService;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::{env, fs};
use uuid::Uuid;

struct Fixture {
    engine: Arc<Engine>,
    workspace: Uuid,
    owner: Uuid,
    /// The project the source task is in, and so the one a proposal is filed in.
    project: Uuid,
    /// The task the agent was working on when it proposed (key `SHP-1`).
    source: Uuid,
    agent: Uuid,
    run: Uuid,
    dir: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

async fn fixture(name: &str) -> Fixture {
    let dir = env::temp_dir().join(format!("hulahoop-{name}-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let owner = db.local_user_id().await.unwrap();
    let engine = Arc::new(Engine::new(db));
    let mut f = Fixture {
        engine,
        workspace,
        owner,
        project: Uuid::nil(),
        source: Uuid::nil(),
        agent: Uuid::nil(),
        run: Uuid::nil(),
        dir,
    };
    let w = f.workspace;
    let project = f
        .ok(format!(
            r#"mutation {{ createProject(workspaceId: "{w}", name: "Shop", prefix: "SHP") {{ id }} }}"#
        ))
        .await;
    f.project = id_of(&project["createProject"]);
    let p = f.project;
    let source = f
        .ok(format!(
            r#"mutation {{ createIssue(projectId: "{p}", title: "Checkout page", body: "") {{ id key }} }}"#
        ))
        .await;
    assert_eq!(source["createIssue"]["key"], "SHP-1", "{source}");
    f.source = id_of(&source["createIssue"]);
    f.agent = agent(&f, "Reviewer").await;
    f.run = run(&f).await;
    f
}

fn id_of(value: &Value) -> Uuid {
    value["id"].as_str().unwrap().parse().unwrap()
}

impl Fixture {
    async fn gql_as(&self, user: Uuid, query: String) -> async_graphql::Response {
        let request = async_graphql::Request::new(query).data(CurrentUser { id: user });
        build_schema(self.engine.clone()).execute(request).await
    }

    /// The data of a query by the workspace's owner, which must succeed.
    async fn ok(&self, query: String) -> Value {
        let response = self.gql_as(self.owner, query).await;
        assert!(response.errors.is_empty(), "{:?}", response.errors);
        response.data.into_json().unwrap()
    }

    /// An open proposal from the fixture's run on the source task.
    async fn propose(&self, title: &str, reason: &str) -> Uuid {
        TaskProposalService::new(&self.engine.db)
            .create(NewTaskProposal {
                workspace_id: self.workspace,
                project_id: Some(self.project),
                issue_id: self.source,
                run_id: self.run,
                agent_id: self.agent,
                title,
                body: "Retry three times, then say so on the task.",
                reason,
            })
            .await
            .unwrap()
            .id
    }

    /// The open proposals as the Inbox reads them.
    async fn listed(&self) -> Vec<Value> {
        let w = self.workspace;
        let d = self
            .ok(format!(
                r#"{{ taskProposals(workspaceId: "{w}") {{ id title body reason state createdAt projectId proposedBy fromTask {{ id key title }} task {{ id key title }} }} }}"#
            ))
            .await;
        d["taskProposals"].as_array().unwrap().clone()
    }

    async fn accept(&self, ids: &[Uuid], priority: Option<&str>) -> Vec<Value> {
        let priority = priority.map_or_else(String::new, |p| format!(r#", priority: "{p}""#));
        let d = self
            .ok(format!(
                r#"mutation {{ acceptProposals(ids: {}{priority}) {{ id state error task {{ id key title }} }} }}"#,
                ids_of(ids)
            ))
            .await;
        d["acceptProposals"].as_array().unwrap().clone()
    }

    async fn dismiss(&self, ids: &[Uuid]) -> Vec<Value> {
        let d = self
            .ok(format!(
                r#"mutation {{ dismissProposals(ids: {}) {{ id state error task {{ id key title }} }} }}"#,
                ids_of(ids)
            ))
            .await;
        d["dismissProposals"].as_array().unwrap().clone()
    }

    async fn state_of(&self, proposal: Uuid) -> String {
        TaskProposalService::new(&self.engine.db)
            .get(proposal)
            .await
            .unwrap()
            .state
    }

    async fn task_count(&self) -> i64 {
        sqlx::query_scalar("select count(*) from issues where workspace_id = ?")
            .bind(self.workspace)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }

    /// A signed-in person who is a member of no workspace.
    async fn stranger(&self) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query(
            "insert into users (id, name, email, created_at) values (?, 'Amy', 'amy@example.test', ?)",
        )
        .bind(id)
        .bind(Utc::now().to_rfc3339())
        .execute(&self.engine.db.pool)
        .await
        .unwrap();
        id
    }
}

fn ids_of(ids: &[Uuid]) -> String {
    let quoted: Vec<String> = ids.iter().map(|id| format!("\"{id}\"")).collect();
    format!("[{}]", quoted.join(", "))
}

async fn agent(f: &Fixture, name: &str) -> Uuid {
    let id = Uuid::now_v7();
    let now = Utc::now().to_rfc3339();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?, ?, ?, 'pi', 'model-x', ?, ?)")
        .bind(id)
        .bind(f.workspace)
        .bind(name)
        .bind(&now)
        .bind(&now)
        .execute(&f.engine.db.pool)
        .await
        .unwrap();
    id
}

async fn run(f: &Fixture) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("insert into runs (id, issue_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?, ?, ?, 1, 'main', 'prompt', '/tmp', 'running', 'model-x', ?)")
        .bind(id)
        .bind(f.source)
        .bind(f.agent)
        .bind(Utc::now().to_rfc3339())
        .execute(&f.engine.db.pool)
        .await
        .unwrap();
    id
}

// Done 1: open proposals are listed with their reason and the task that raised them.
#[tokio::test]
async fn open_proposals_are_listed_with_their_reason_and_source_task() {
    let f = fixture("proposals-listed").await;
    let first = f.propose("Retry a failed upload", "seen in the log").await;
    let second = f.propose("Cache the price list", "slow page").await;
    let decided = f.propose("Rename the cart", "naming").await;
    f.dismiss(&[decided]).await;

    let listed = f.listed().await;
    let ids: Vec<&str> = listed.iter().map(|p| p["id"].as_str().unwrap()).collect();
    assert_eq!(
        ids,
        vec![second.to_string(), first.to_string()],
        "open ones only, newest first: {listed:?}"
    );
    let one = &listed[1];
    assert_eq!(one["title"], "Retry a failed upload");
    assert_eq!(one["reason"], "seen in the log");
    assert_eq!(one["body"], "Retry three times, then say so on the task.");
    assert_eq!(one["state"], "open");
    assert_eq!(one["proposedBy"], "Reviewer");
    assert_eq!(one["projectId"], f.project.to_string());
    assert_eq!(
        one["fromTask"],
        json!({"id": f.source.to_string(), "key": "SHP-1", "title": "Checkout page"})
    );
    assert!(one["task"].is_null(), "{one}");
    assert!(one["createdAt"].is_string(), "{one}");
}

// Done 2: accepting files a Backlog task in the proposal's project, at medium
// unless chosen, takes it off the list, and the task says where it came from.
#[tokio::test]
async fn accepting_files_a_backlog_task_that_links_back_to_its_source() {
    let f = fixture("proposals-accept").await;
    let proposal = f.propose("Retry a failed upload", "seen in the log").await;

    let outcomes = f.accept(&[proposal], None).await;
    assert_eq!(outcomes.len(), 1, "{outcomes:?}");
    let outcome = &outcomes[0];
    assert_eq!(outcome["id"], proposal.to_string());
    assert_eq!(outcome["state"], "accepted");
    assert!(outcome["error"].is_null(), "{outcome}");
    assert_eq!(outcome["task"]["key"], "SHP-2", "{outcome}");
    let task = outcome["task"]["id"].as_str().unwrap();

    assert!(f.listed().await.is_empty(), "no longer listed");
    let d = f
        .ok(format!(
            r#"{{ issue(id: "{task}") {{ status priority projectId proposedFrom {{ proposedBy reason fromTask {{ id key title }} }} }} }}"#
        ))
        .await;
    let issue = &d["issue"];
    assert_eq!(issue["status"], "backlog", "{issue}");
    assert_eq!(issue["priority"], "medium", "{issue}");
    assert_eq!(issue["projectId"], f.project.to_string(), "{issue}");
    assert_eq!(
        issue["proposedFrom"],
        json!({
            "proposedBy": "Reviewer",
            "reason": "seen in the log",
            "fromTask": {"id": f.source.to_string(), "key": "SHP-1", "title": "Checkout page"},
        })
    );
}

#[tokio::test]
async fn accepting_with_a_priority_files_the_task_at_that_priority() {
    let f = fixture("proposals-priority").await;
    let proposal = f.propose("Retry a failed upload", "seen in the log").await;

    let outcomes = f.accept(&[proposal], Some("high")).await;
    let task = outcomes[0]["task"]["id"].as_str().unwrap();
    let d = f
        .ok(format!(r#"{{ issue(id: "{task}") {{ priority }} }}"#))
        .await;
    assert_eq!(d["issue"]["priority"], "high");
}

#[tokio::test]
async fn an_ordinary_task_was_proposed_from_nothing() {
    let f = fixture("proposals-ordinary").await;
    let s = f.source;
    let d = f
        .ok(format!(
            r#"{{ issue(id: "{s}") {{ proposedFrom {{ reason }} }} }}"#
        ))
        .await;
    assert!(d["issue"]["proposedFrom"].is_null(), "{d}");
}

#[tokio::test]
async fn an_unknown_priority_decides_nothing() {
    let f = fixture("proposals-bad-priority").await;
    let a = f.propose("Retry a failed upload", "seen in the log").await;
    let b = f.propose("Cache the price list", "slow page").await;
    let before = f.task_count().await;

    let response = f
        .gql_as(
            f.owner,
            format!(
                r#"mutation {{ acceptProposals(ids: {}, priority: "whenever") {{ id }} }}"#,
                ids_of(&[a, b])
            ),
        )
        .await;
    assert!(
        !response.errors.is_empty(),
        "an unknown priority is refused"
    );
    assert_eq!(f.task_count().await, before);
    assert_eq!(f.listed().await.len(), 2, "both still open");
}

// Done 3: dismissing takes it off the list and keeps it stored as dismissed.
#[tokio::test]
async fn dismissing_removes_it_from_the_list_and_keeps_it_dismissed() {
    let f = fixture("proposals-dismiss").await;
    let proposal = f.propose("Retry a failed upload", "seen in the log").await;
    let before = f.task_count().await;

    let outcomes = f.dismiss(&[proposal]).await;
    assert_eq!(outcomes.len(), 1, "{outcomes:?}");
    assert_eq!(outcomes[0]["id"], proposal.to_string());
    assert_eq!(outcomes[0]["state"], "dismissed");
    assert!(outcomes[0]["error"].is_null(), "{:?}", outcomes[0]);
    assert!(outcomes[0]["task"].is_null(), "{:?}", outcomes[0]);

    assert!(f.listed().await.is_empty());
    assert_eq!(f.state_of(proposal).await, "dismissed", "kept, not deleted");
    assert_eq!(f.task_count().await, before, "dismissing files no task");
}

// Done 4: several are accepted or dismissed in one call.
#[tokio::test]
async fn several_are_accepted_in_one_call() {
    let f = fixture("proposals-accept-many").await;
    let ids = [
        f.propose("One", "r1").await,
        f.propose("Two", "r2").await,
        f.propose("Three", "r3").await,
    ];
    let before = f.task_count().await;

    let outcomes = f.accept(&ids, None).await;
    let order: Vec<&str> = outcomes.iter().map(|o| o["id"].as_str().unwrap()).collect();
    let wanted: Vec<String> = ids.iter().map(Uuid::to_string).collect();
    assert_eq!(order, wanted, "one outcome per id, in order");
    assert!(outcomes
        .iter()
        .all(|o| o["state"] == "accepted" && o["error"].is_null()));
    assert_eq!(f.task_count().await, before + 3);
    assert!(f.listed().await.is_empty());
}

#[tokio::test]
async fn several_are_dismissed_in_one_call() {
    let f = fixture("proposals-dismiss-many").await;
    let ids = [
        f.propose("One", "r1").await,
        f.propose("Two", "r2").await,
        f.propose("Three", "r3").await,
    ];

    let outcomes = f.dismiss(&ids).await;
    assert_eq!(outcomes.len(), 3, "{outcomes:?}");
    assert!(outcomes
        .iter()
        .all(|o| o["state"] == "dismissed" && o["error"].is_null()));
    assert!(f.listed().await.is_empty());
    for id in ids {
        assert_eq!(f.state_of(id).await, "dismissed");
    }
}

#[tokio::test]
async fn one_decided_or_unknown_proposal_does_not_fail_the_others() {
    let f = fixture("proposals-mixed").await;
    let open = f.propose("Still open", "r1").await;
    let taken = f.propose("Already taken", "r2").await;
    f.accept(&[taken], None).await;
    let unknown = Uuid::now_v7();
    let before = f.task_count().await;

    let outcomes = f.accept(&[open, taken, unknown], None).await;
    assert_eq!(outcomes.len(), 3, "{outcomes:?}");
    assert_eq!(outcomes[0]["id"], open.to_string());
    assert_eq!(outcomes[0]["state"], "accepted");
    assert!(outcomes[0]["error"].is_null(), "{:?}", outcomes[0]);
    assert_eq!(outcomes[1]["id"], taken.to_string());
    assert_eq!(outcomes[1]["state"], "accepted", "its current state");
    assert!(
        outcomes[1]["error"]
            .as_str()
            .is_some_and(|e| e.contains("already accepted")),
        "{:?}",
        outcomes[1]
    );
    assert_eq!(outcomes[2]["id"], unknown.to_string());
    assert!(outcomes[2]["state"].is_null(), "{:?}", outcomes[2]);
    assert!(
        outcomes[2]["error"]
            .as_str()
            .is_some_and(|e| e.contains("no such proposal")),
        "{:?}",
        outcomes[2]
    );
    assert_eq!(f.task_count().await, before + 1, "exactly one task filed");
}

// Done 6: a person who cannot reach a workspace sees none of its proposals
// and can decide none.
#[tokio::test]
async fn a_non_member_sees_no_proposals() {
    let f = fixture("proposals-stranger-list").await;
    f.propose("Retry a failed upload", "seen in the log").await;
    let stranger = f.stranger().await;
    let w = f.workspace;

    let response = f
        .gql_as(
            stranger,
            format!(r#"{{ taskProposals(workspaceId: "{w}") {{ id title }} }}"#),
        )
        .await;
    let errors = format!("{:?}", response.errors);
    assert!(
        errors.contains("you are not a member of this workspace"),
        "{errors}"
    );
    let data = response.data.into_json().unwrap();
    assert!(
        !data.to_string().contains("Retry a failed upload"),
        "no proposal leaks: {data}"
    );
}

#[tokio::test]
async fn a_non_member_can_decide_no_proposal() {
    let f = fixture("proposals-stranger-decide").await;
    let a = f.propose("Retry a failed upload", "seen in the log").await;
    let b = f.propose("Cache the price list", "slow page").await;
    let stranger = f.stranger().await;
    let before = f.task_count().await;

    for mutation in ["acceptProposals", "dismissProposals"] {
        let response = f
            .gql_as(
                stranger,
                format!(
                    r#"mutation {{ {mutation}(ids: {}) {{ id state error task {{ id }} }} }}"#,
                    ids_of(&[a, b])
                ),
            )
            .await;
        assert!(response.errors.is_empty(), "{:?}", response.errors);
        let data = response.data.into_json().unwrap();
        let outcomes = data[mutation].as_array().unwrap();
        assert_eq!(outcomes.len(), 2, "{data}");
        for (outcome, id) in outcomes.iter().zip([a, b]) {
            assert_eq!(outcome["id"], id.to_string());
            assert!(outcome["state"].is_null(), "{mutation}: {outcome}");
            assert!(outcome["task"].is_null(), "{mutation}: {outcome}");
            assert_eq!(
                outcome["error"],
                json!(format!("no such proposal: {id}")),
                "{mutation}: {outcome}"
            );
        }
    }
    assert_eq!(f.task_count().await, before, "nothing filed");
    assert_eq!(f.state_of(a).await, "open");
    assert_eq!(f.state_of(b).await, "open");
}

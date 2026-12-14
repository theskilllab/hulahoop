//! Acceptance tests for "Check workspace membership on GraphQL reads" (piece 2
//! of the GraphQL membership plan).
//!
//! The contract these tests fix:
//! - A read that names a workspace the caller is not a member of is refused:
//!   `you are not a member of this workspace`.
//! - A read that names a task, run or project of such a workspace reads like
//!   an id that does not exist: `no such task|run|project: {id}`.
//! - `issue`, `run`, `milestone`, `artifact` and `repo` of such a workspace
//!   are `null`, exactly as for an id that does not exist.
//! - `workspaces` lists only the caller's workspaces.
//! - No `CurrentUser`: `sign in first`, from every one of them.
//! - A member's reads answer as before.

use super::{guarded, Fixture, Guarded, GUARD_WORDS};
use async_graphql::Request;
use futures::StreamExt;
use hulahoop_server::auth::CurrentUser;
use hulahoop_server::gql;
use serde_json::{json, Value};
use uuid::Uuid;

const NOT_A_MEMBER: &str = "you are not a member of this workspace";

/// The sixteen reads that name a workspace, each asking about `workspace`.
fn workspace_reads(f: &Fixture, w: Uuid) -> Vec<Guarded> {
    let agent = f.agent;
    let calls = [
        (
            "workspaceMembers",
            format!(r#"workspaceMembers(workspaceId: "{w}") {{ __typename }}"#),
        ),
        (
            "lumiMessages",
            format!(r#"lumiMessages(workspaceId: "{w}") {{ __typename }}"#),
        ),
        (
            "projects",
            format!(r#"projects(workspaceId: "{w}") {{ __typename }}"#),
        ),
        (
            "agents",
            format!(r#"agents(workspaceId: "{w}") {{ __typename }}"#),
        ),
        (
            "readyMarkerUsed",
            format!(r#"readyMarkerUsed(workspaceId: "{w}")"#),
        ),
        (
            "issues",
            format!(r#"issues(workspaceId: "{w}") {{ __typename }}"#),
        ),
        (
            "doneIssueCount",
            format!(r#"doneIssueCount(workspaceId: "{w}")"#),
        ),
        (
            "milestones",
            format!(r#"milestones(workspaceId: "{w}") {{ __typename }}"#),
        ),
        (
            "skills",
            format!(r#"skills(workspaceId: "{w}") {{ __typename }}"#),
        ),
        (
            "skillUsage",
            format!(r#"skillUsage(workspaceId: "{w}") {{ __typename }}"#),
        ),
        (
            "memories",
            format!(r#"memories(workspaceId: "{w}") {{ __typename }}"#),
        ),
        (
            "workflow",
            format!(r#"workflow(workspaceId: "{w}") {{ __typename }}"#),
        ),
        (
            "artifacts",
            format!(r#"artifacts(workspaceId: "{w}") {{ __typename }}"#),
        ),
        (
            "recentRuns",
            format!(r#"recentRuns(workspaceId: "{w}") {{ __typename }}"#),
        ),
        (
            "agentActivity",
            format!(r#"agentActivity(workspaceId: "{w}", agentId: "{agent}") {{ __typename }}"#),
        ),
        (
            "costReport",
            format!(r#"costReport(workspaceId: "{w}", period: "7d")"#),
        ),
    ];
    calls
        .into_iter()
        .map(|(name, call)| guarded(name, format!("{{ {call} }}"), NOT_A_MEMBER.into()))
        .collect()
}

/// The reads that name one task, run or project of workspace one.
fn entity_reads(f: &Fixture) -> Vec<Guarded> {
    let (t, run, project, own) = (f.target, f.run, f.project, f.own);
    let no_task = format!("no such task: {t}");
    let no_run = format!("no such run: {run}");
    let no_project = format!("no such project: {project}");
    let q = |call: String| format!("{{ {call} }}");
    vec![
        guarded(
            "runs",
            q(format!(r#"runs(issueId: "{t}") {{ id }}"#)),
            no_task.clone(),
        ),
        guarded(
            "reviews",
            q(format!(r#"reviews(issueId: "{t}") {{ __typename }}"#)),
            no_task.clone(),
        ),
        guarded(
            "comments",
            q(format!(r#"comments(issueId: "{t}") {{ id }}"#)),
            no_task.clone(),
        ),
        guarded(
            "mcpCalls (issueId)",
            q(format!(r#"mcpCalls(issueId: "{t}") {{ __typename }}"#)),
            no_task,
        ),
        guarded(
            "runEvents",
            q(format!(r#"runEvents(runId: "{run}") {{ __typename }}"#)),
            no_run.clone(),
        ),
        guarded(
            "mcpCalls (runId)",
            q(format!(r#"mcpCalls(runId: "{run}") {{ __typename }}"#)),
            no_run.clone(),
        ),
        guarded(
            "mcpCalls (their own task, our run)",
            q(format!(
                r#"mcpCalls(issueId: "{own}", runId: "{run}") {{ __typename }}"#
            )),
            no_run,
        ),
        guarded(
            "repos",
            q(format!(r#"repos(projectId: "{project}") {{ id }}"#)),
            no_project.clone(),
        ),
        guarded(
            "preflight",
            q(format!(
                r#"preflight(projectId: "{project}") {{ __typename }}"#
            )),
            no_project,
        ),
    ]
}

/// The five reads of one thing by id: the field and the id of workspace one.
fn option_reads(f: &Fixture) -> Vec<(&'static str, Uuid)> {
    vec![
        ("issue", f.target),
        ("run", f.run),
        ("milestone", f.milestone),
        ("artifact", f.artifact),
        ("repo", f.repo),
    ]
}

fn option_query(field: &str, id: Uuid) -> String {
    format!(r#"{{ {field}(id: "{id}") {{ id }} }}"#)
}

fn all_reads(f: &Fixture) -> Vec<Guarded> {
    let mut all = workspace_reads(f, f.one);
    all.extend(entity_reads(f));
    all
}

impl Fixture {
    /// The first message of the `runDiff` subscription as `user`: the error's
    /// message, or `None` when it carried none.
    async fn first_diff_error(&self, user: Option<Uuid>) -> Option<String> {
        let run = self.run;
        let mut request = Request::new(format!(
            r#"subscription {{ runDiff(runId: "{run}") {{ runId }} }}"#
        ));
        if let Some(id) = user {
            request = request.data(CurrentUser { id });
        }
        let schema = gql::build_schema(self.engine.clone());
        let mut stream = Box::pin(schema.execute_stream(request));
        let first = stream
            .next()
            .await
            .expect("the subscription sends a first message");
        first.errors.first().map(|e| e.message.clone())
    }

    async fn workspace_names(&self, user: Uuid) -> Vec<String> {
        let answer = self.ok(user, "{ workspaces { name } }").await;
        answer["workspaces"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| w["name"].as_str().unwrap().to_string())
            .collect()
    }
}

#[tokio::test]
async fn an_outsider_is_refused_every_read_of_another_workspace() {
    let f = fixture_for_reads().await;
    let all = all_reads(&f);
    assert_eq!(
        all.len(),
        25,
        "16 workspace reads and 9 by task, run or project"
    );
    for entry in all {
        let answer = f.ask(Some(f.outsider), &entry.query).await;
        assert_eq!(
            answer,
            Err(entry.refusal.clone()),
            "{} as the outsider",
            entry.name
        );
    }
}

#[tokio::test]
async fn an_outsider_reads_null_for_one_thing_of_another_workspace() {
    let f = fixture_for_reads().await;
    for (field, id) in option_reads(&f) {
        let theirs = f.ask(Some(f.outsider), &option_query(field, id)).await;
        assert_eq!(
            theirs,
            Ok(json!({ field: null })),
            "{field} as the outsider"
        );
        let missing = option_query(field, Uuid::now_v7());
        let unknown = f.ask(Some(f.outsider), &missing).await;
        assert_eq!(
            theirs, unknown,
            "{field}: another workspace's reads like a missing id"
        );
    }
}

#[tokio::test]
async fn an_outsider_cannot_watch_another_workspaces_diff() {
    let f = fixture_for_reads().await;
    let run = f.run;
    assert_eq!(
        f.first_diff_error(Some(f.outsider)).await,
        Some(format!("no such run: {run}"))
    );
    assert_eq!(f.first_diff_error(None).await, Some("sign in first".into()));
    assert_eq!(f.first_diff_error(Some(f.owner)).await, None);
}

#[tokio::test]
async fn workspaces_lists_only_the_callers_own() {
    let f = fixture_for_reads().await;
    assert_eq!(f.workspace_names(f.outsider).await, ["Elsewhere"]);
    let mine = f.workspace_names(f.owner).await;
    assert_eq!(mine.len(), 2, "the owner is in both: {mine:?}");
    assert!(mine.contains(&"Elsewhere".to_string()));
}

#[tokio::test]
async fn a_request_with_no_user_is_asked_to_sign_in_on_every_read() {
    let f = fixture_for_reads().await;
    let mut queries: Vec<(String, String)> = all_reads(&f)
        .into_iter()
        .map(|entry| (entry.name.to_string(), entry.query))
        .collect();
    for (field, id) in option_reads(&f) {
        queries.push((field.to_string(), option_query(field, id)));
        queries.push((
            format!("{field} (missing id)"),
            option_query(field, Uuid::now_v7()),
        ));
    }
    queries.push(("workspaces".into(), "{ workspaces { id } }".into()));
    for (name, query) in queries {
        let answer = f.ask(None, &query).await;
        assert_eq!(answer, Err("sign in first".into()), "{name} with no user");
    }
}

#[tokio::test]
async fn a_member_reads_as_before() {
    let f = fixture_for_reads().await;
    for entry in all_reads(&f) {
        f.ok(f.owner, &entry.query).await;
    }
    for (field, id) in option_reads(&f) {
        let answer = f.ok(f.owner, &option_query(field, id)).await;
        assert_eq!(
            answer[field]["id"],
            Value::String(id.to_string()),
            "{field} as a member"
        );
    }
}

#[tokio::test]
async fn an_outsider_reads_their_own_workspace() {
    let f = fixture_for_reads().await;
    let (two, own) = (f.two, f.own);
    let listed = f
        .ok(
            f.outsider,
            &format!(r#"{{ issues(workspaceId: "{two}") {{ id }} }}"#),
        )
        .await;
    assert_eq!(listed, json!({ "issues": [{ "id": own.to_string() }] }));
    let one = f.ok(f.outsider, &option_query("issue", own)).await;
    assert_eq!(one, json!({ "issue": { "id": own.to_string() } }));
    for entry in workspace_reads(&f, two) {
        if let Err(message) = f.ask(Some(f.outsider), &entry.query).await {
            let guard = GUARD_WORDS.iter().any(|word| message.starts_with(word));
            assert!(
                !guard,
                "{} on their own workspace was stopped by a guard: {message}",
                entry.name
            );
        }
    }
}

/// `IssueService::list` filters by the workspace first: another workspace's
/// project named beside one's own workspace lists nothing.
#[tokio::test]
async fn another_workspaces_project_lists_no_task() {
    let f = fixture_for_reads().await;
    let (two, project) = (f.two, f.project);
    let query = format!(r#"{{ issues(workspaceId: "{two}", projectId: "{project}") {{ id }} }}"#);
    assert_eq!(f.ok(f.outsider, &query).await, json!({ "issues": [] }));
}

async fn fixture_for_reads() -> Fixture {
    super::fixture().await
}

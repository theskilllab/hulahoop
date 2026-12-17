//! Acceptance tests for "Add the GraphQL membership guard and check it on task
//! writes" (piece 1 of the GraphQL membership plan).
//!
//! The contract these tests fix:
//! - Every task and run mutation, and `createIssue`, asks whether the caller is
//!   a member of the workspace the named row belongs to.
//! - No `CurrentUser`: `sign in first`, before any row is read.
//! - An entity id in a workspace the caller is not a member of reads exactly
//!   like an id that does not exist: `no such task: {id}`, `no such run: {id}`,
//!   `no such project: {id}`, `no such repository: {id}`.
//! - A workspace id the caller is not a member of:
//!   `you are not a member of this workspace`.
//! - A refused call writes nothing; a member's call works as before.
//! - The person who creates a workspace is an owner of it, and so is the
//!   machine account.

use async_graphql::Request;
use chrono::Utc;
use hulahoop_server::auth::CurrentUser;
use hulahoop_server::db::Db;
use hulahoop_server::engine::Engine;
use hulahoop_server::gql;
use hulahoop_server::services::{ArtifactService, MemberService, MilestoneService};
use hulahoop_server::tasks::NewIssue;
use serde_json::Value;
use sqlx::AssertSqlSafe;
use std::path::PathBuf;
use std::sync::Arc;
use std::{env, fs};
use uuid::Uuid;

#[path = "gql_membership/reads.rs"]
mod reads;
#[path = "gql_membership/writes.rs"]
mod writes;

/// The wording a guard gives; a member's call that fails for another reason
/// must give none of these.
const GUARD_WORDS: [&str; 3] = [
    "sign in first",
    "no such ",
    "you are not a member of this workspace",
];

struct Fixture {
    engine: Arc<Engine>,
    dir: PathBuf,
    /// The machine account: an owner of both workspaces.
    owner: Uuid,
    /// A member of workspace two only.
    outsider: Uuid,
    /// Workspace one, `Local`.
    one: Uuid,
    /// Project "Orchard" of workspace one, and its repository.
    project: Uuid,
    repo: Uuid,
    /// Tasks of workspace one.
    target: Uuid,
    parent: Uuid,
    sub: Uuid,
    loose: Uuid,
    /// A task of workspace one with no project and no repository.
    bare: Uuid,
    /// A queued run of `target`.
    run: Uuid,
    /// Workspace two's own task.
    own: Uuid,
    /// Workspace two, `Elsewhere`.
    two: Uuid,
    /// The agent of workspace one.
    agent: Uuid,
    /// A milestone and a document artifact of workspace one.
    milestone: Uuid,
    artifact: Uuid,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

async fn exec(db: &Db, sql: &str, binds: &[Uuid]) {
    let mut query = sqlx::query(AssertSqlSafe(sql));
    for bind in binds {
        query = query.bind(*bind);
    }
    query.execute(&db.pool).await.unwrap();
}

/// A project with one repository and an agent in workspace one, all by SQL.
async fn seed_project(db: &Db, one: Uuid) -> (Uuid, Uuid, Uuid) {
    let (project, repo, agent) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now().to_rfc3339();
    let rows = [
        ("insert into projects (id, workspace_id, name, prefix, created_at) values (?,?,'Orchard','ORC',NOW)", vec![project, one]),
        ("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?,'orchard','/tmp/orchard','1',NOW)", vec![repo, project]),
        ("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,'Picker','pi','model-x',NOW,NOW)", vec![agent, one]),
    ];
    for (sql, binds) in rows {
        exec(db, &sql.replace("NOW", &format!("'{now}'")), &binds).await;
    }
    (project, repo, agent)
}

/// A person who is a member of `workspace` only.
async fn seed_person(db: &Db, workspace: Uuid, name: &str, role: &str) -> Uuid {
    let person = Uuid::now_v7();
    let now = Utc::now().to_rfc3339();
    let user = format!("insert into users (id, name, email, created_at) values (?, '{name}', '{name}@example.test', '{now}')");
    exec(db, &user, &[person]).await;
    let member = format!(
        "insert into workspace_members (workspace_id, user_id, role) values (?, ?, '{role}')"
    );
    exec(db, &member, &[workspace, person]).await;
    person
}

async fn file(engine: &Engine, workspace: Uuid, project: Option<Uuid>, title: &str) -> Uuid {
    engine
        .create_issue(NewIssue {
            workspace_id: Some(workspace),
            project_id: project,
            title: title.into(),
            ..NewIssue::default()
        })
        .await
        .unwrap()
        .id
}

async fn seed_run(db: &Db, task: Uuid, agent: Uuid, repo: Uuid) -> Uuid {
    let run = Uuid::now_v7();
    let now = Utc::now().to_rfc3339();
    let sql = format!("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,?,1,'main','prompt','/tmp/orchard-run','queued','model-x','{now}')");
    exec(db, &sql, &[run, task, repo, agent]).await;
    exec(db, "update issues set pr_number = 7 where id = ?", &[task]).await;
    run
}

async fn fixture() -> Fixture {
    let dir = env::temp_dir().join(format!("hulahoop-gql-membership-{}", Uuid::now_v7()));
    let db = Db::open(&dir).await.unwrap();
    let one = db.seed_local().await.unwrap();
    let owner = db.local_user_id().await.unwrap();
    let (project, repo, agent) = seed_project(&db, one).await;
    let engine = Arc::new(Engine::new(db));
    let two = engine
        .create_workspace("Elsewhere", Some("ELS"), None)
        .await
        .unwrap()
        .id;
    let outsider = seed_person(&engine.db, two, "Wren", "member").await;
    let target = file(&engine, one, Some(project), "Prune the pear trees").await;
    let parent = file(&engine, one, Some(project), "Plant the hedge").await;
    let loose = file(&engine, one, Some(project), "Mend the gate").await;
    let bare = file(&engine, one, None, "Count the beehives").await;
    let own = file(&engine, two, None, "Paint the shed").await;
    let sub = engine
        .create_sub_task(parent, "Dig the trench")
        .await
        .unwrap()
        .id;
    let run = seed_run(&engine.db, target, agent, repo).await;
    let (milestone, artifact) = seed_documents(&engine.db, one, target).await;
    Fixture {
        engine,
        dir,
        owner,
        outsider,
        one,
        project,
        repo,
        target,
        parent,
        sub,
        loose,
        bare,
        run,
        own,
        two,
        agent,
        milestone,
        artifact,
    }
}

/// A milestone of workspace one and a plan on its task `target`.
async fn seed_documents(db: &Db, one: Uuid, target: Uuid) -> (Uuid, Uuid) {
    let milestone = MilestoneService::new(db)
        .create(one, None, "Spring planting".into(), String::new(), None)
        .await
        .unwrap()
        .id;
    let artifact = ArtifactService::new(db)
        .create_document(
            one,
            "Pruning plan".into(),
            "plan".into(),
            "Cut back the old wood.".into(),
            Some(target),
            None,
            "Picker".into(),
            true,
        )
        .await
        .unwrap()
        .id;
    (milestone, artifact)
}

impl Fixture {
    /// The app's GraphQL as `user` (or nobody): the data, or the first error's
    /// message.
    async fn ask(&self, user: Option<Uuid>, query: &str) -> Result<Value, String> {
        let mut request = Request::new(query);
        if let Some(id) = user {
            request = request.data(CurrentUser { id });
        }
        let response = gql::build_schema(self.engine.clone())
            .execute(request)
            .await;
        match response.errors.first() {
            Some(error) => Err(error.message.clone()),
            None => Ok(response.data.into_json().unwrap()),
        }
    }

    async fn ok(&self, user: Uuid, query: &str) -> Value {
        self.ask(Some(user), query)
            .await
            .unwrap_or_else(|e| panic!("{query} was refused: {e}"))
    }

    async fn scalar(&self, sql: &str) -> String {
        sqlx::query_scalar(AssertSqlSafe(sql))
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }

    /// Everything a guarded mutation could write: every task's ready marker,
    /// status, title and project, the comments, links, runs and runner jobs.
    async fn snapshot(&self) -> Vec<String> {
        let reads = [
            "select coalesce(group_concat(row, '|'), '') from (select hex(id) || ':' || ready || ':' || status || ':' || title || ':' || coalesce(hex(project_id), '-') as row from issues order by id)",
            "select coalesce(group_concat(row, '|'), '') from (select hex(issue_id) || ':' || hex(linked_id) || ':' || kind || ':' || coalesce(position, '-') as row from issue_links order by 1)",
            "select coalesce(group_concat(row, '|'), '') from (select hex(id) || ':' || status as row from runs order by id)",
            "select cast(count(*) as text) from comments",
            "select cast(count(*) as text) from runner_jobs",
        ];
        let mut out = Vec::new();
        for sql in reads {
            out.push(self.scalar(sql).await);
        }
        out
    }
}

/// A guarded mutation: its name, its text and what the outsider is told.
struct Guarded {
    name: &'static str,
    query: String,
    refusal: String,
}

fn guarded(name: &'static str, query: String, refusal: String) -> Guarded {
    Guarded {
        name,
        query,
        refusal,
    }
}

/// The mutations that name one task of workspace one.
fn task_writes(f: &Fixture) -> Vec<Guarded> {
    let t = f.target;
    let no_task = format!("no such task: {t}");
    let one = |name, call: String| guarded(name, format!("mutation {{ {call} }}"), no_task.clone());
    vec![
        one(
            "setIssueReady",
            format!(r#"setIssueReady(issueId: "{t}", ready: true) {{ id }}"#),
        ),
        one(
            "updateIssue",
            format!(r#"updateIssue(id: "{t}", title: "Taken over") {{ id }}"#),
        ),
        one(
            "moveIssue",
            format!(r#"moveIssue(issueId: "{t}", status: "todo") {{ id }}"#),
        ),
        one(
            "mergeIssue",
            format!(r#"mergeIssue(issueId: "{t}") {{ id }}"#),
        ),
        one(
            "reopenIssue",
            format!(r#"reopenIssue(issueId: "{t}") {{ id }}"#),
        ),
        one(
            "planIssue",
            format!(r#"planIssue(issueId: "{t}", planned: true) {{ id }}"#),
        ),
        one(
            "addComment",
            format!(r#"addComment(issueId: "{t}", body: "Hello there") {{ id }}"#),
        ),
        one("startRun", format!(r#"startRun(issueId: "{t}") {{ id }}"#)),
        one(
            "abandonIssue",
            format!(r#"abandonIssue(issueId: "{t}", reason: "Not mine") {{ id }}"#),
        ),
        one(
            "resumeIssue",
            format!(r#"resumeIssue(issueId: "{t}", answer: "Go on") {{ id }}"#),
        ),
        one(
            "answerLumiQuestion",
            format!(r#"answerLumiQuestion(issueId: "{t}", answer: "Yes") {{ id }}"#),
        ),
        one("passTurn", format!(r#"passTurn(issueId: "{t}") {{ id }}"#)),
        one(
            "requestChanges",
            format!(r#"requestChanges(issueId: "{t}", body: "Redo it") {{ id }}"#),
        ),
        one(
            "recheckPullRequest",
            format!(r#"recheckPullRequest(issueId: "{t}") {{ id }}"#),
        ),
        one(
            "clearRunCap",
            format!(r#"clearRunCap(issueId: "{t}") {{ id }}"#),
        ),
    ]
}

/// The mutations about sub-tasks and after links, each id of workspace one
/// in turn beside the outsider's own task.
fn link_writes(f: &Fixture) -> Vec<Guarded> {
    let (p, s, l, own) = (f.parent, f.sub, f.loose, f.own);
    let no = |id: Uuid| format!("no such task: {id}");
    let m = |call: String| format!("mutation {{ {call} }}");
    vec![
        guarded(
            "createSubTask",
            m(format!(
                r#"createSubTask(parentId: "{p}", title: "Sneak in") {{ id }}"#
            )),
            no(p),
        ),
        guarded(
            "detachSubTask",
            m(format!(r#"detachSubTask(issueId: "{s}") {{ id }}"#)),
            no(s),
        ),
        guarded(
            "reorderSubTasks",
            m(format!(
                r#"reorderSubTasks(parentId: "{p}", issueIds: ["{s}"]) {{ id }}"#
            )),
            no(p),
        ),
        guarded(
            "linkSubTask (their parent)",
            m(format!(
                r#"linkSubTask(parentId: "{p}", issueId: "{own}") {{ issue {{ id }} }}"#
            )),
            no(p),
        ),
        guarded(
            "linkSubTask (their task)",
            m(format!(
                r#"linkSubTask(parentId: "{own}", issueId: "{l}") {{ issue {{ id }} }}"#
            )),
            no(l),
        ),
        guarded(
            "addAfterLink (their task first)",
            m(format!(
                r#"addAfterLink(issueId: "{l}", afterId: "{own}") {{ id }}"#
            )),
            no(l),
        ),
        guarded(
            "addAfterLink (their task after)",
            m(format!(
                r#"addAfterLink(issueId: "{own}", afterId: "{l}") {{ id }}"#
            )),
            no(l),
        ),
        guarded(
            "removeAfterLink (their task first)",
            m(format!(
                r#"removeAfterLink(issueId: "{l}", afterId: "{own}") {{ id }}"#
            )),
            no(l),
        ),
        guarded(
            "removeAfterLink (their task after)",
            m(format!(
                r#"removeAfterLink(issueId: "{own}", afterId: "{l}") {{ id }}"#
            )),
            no(l),
        ),
    ]
}

/// `cancelRun`, a project moved onto the outsider's own task, and the three
/// ways of filing a task into workspace one.
fn other_writes(f: &Fixture) -> Vec<Guarded> {
    let (run, own, project, repo, one) = (f.run, f.own, f.project, f.repo, f.one);
    let m = |call: String| format!("mutation {{ {call} }}");
    vec![
        guarded(
            "cancelRun",
            m(format!(r#"cancelRun(runId: "{run}") {{ id }}"#)),
            format!("no such run: {run}"),
        ),
        guarded(
            "updateIssue (their project)",
            m(format!(
                r#"updateIssue(id: "{own}", projectId: "{project}") {{ id }}"#
            )),
            format!("no such project: {project}"),
        ),
        guarded(
            "createIssue (workspaceId)",
            m(format!(
                r#"createIssue(workspaceId: "{one}", title: "Planted", body: "") {{ id }}"#
            )),
            "you are not a member of this workspace".into(),
        ),
        guarded(
            "createIssue (projectId)",
            m(format!(
                r#"createIssue(projectId: "{project}", title: "Planted", body: "") {{ id }}"#
            )),
            format!("no such project: {project}"),
        ),
        guarded(
            "createIssue (repoId)",
            m(format!(
                r#"createIssue(repoId: "{repo}", title: "Planted", body: "") {{ id }}"#
            )),
            format!("no such repository: {repo}"),
        ),
    ]
}

fn all_guarded(f: &Fixture) -> Vec<Guarded> {
    let mut all = task_writes(f);
    all.extend(link_writes(f));
    all.extend(other_writes(f));
    all
}

#[tokio::test]
async fn an_outsider_is_refused_and_nothing_changes() {
    let f = fixture().await;
    let before = f.snapshot().await;
    let all = all_guarded(&f);
    assert_eq!(all.len(), 29, "22 task and run mutations, 3 extra link pairs, updateIssue's project and createIssue three ways");
    for entry in all {
        let answer = f.ask(Some(f.outsider), &entry.query).await;
        assert_eq!(
            answer,
            Err(entry.refusal.clone()),
            "{} as the outsider",
            entry.name
        );
        assert_eq!(
            f.snapshot().await,
            before,
            "{} as the outsider wrote something",
            entry.name
        );
    }
}

#[tokio::test]
async fn an_id_that_does_not_exist_reads_the_same() {
    let f = fixture().await;
    for user in [f.outsider, f.owner] {
        let missing = Uuid::now_v7();
        let ready =
            format!(r#"mutation {{ setIssueReady(issueId: "{missing}", ready: true) {{ id }} }}"#);
        let answer = f.ask(Some(user), &ready).await;
        assert_eq!(answer, Err(format!("no such task: {missing}")));
        let cancel = format!(r#"mutation {{ cancelRun(runId: "{missing}") {{ id }} }}"#);
        let answer = f.ask(Some(user), &cancel).await;
        assert_eq!(answer, Err(format!("no such run: {missing}")));
    }
}

#[tokio::test]
async fn a_request_with_no_user_is_asked_to_sign_in() {
    let f = fixture().await;
    let before = f.snapshot().await;
    for entry in all_guarded(&f) {
        let answer = f.ask(None, &entry.query).await;
        assert_eq!(
            answer,
            Err("sign in first".into()),
            "{} with no user",
            entry.name
        );
        assert_eq!(
            f.snapshot().await,
            before,
            "{} with no user wrote something",
            entry.name
        );
    }
}

impl Fixture {
    async fn issue_field(&self, task: Uuid, column: &str) -> String {
        let sql = format!(
            "select cast({column} as text) from issues where id = x'{}'",
            task.simple()
        );
        self.scalar(&sql).await
    }

    async fn count(&self, sql: &str) -> String {
        self.scalar(&format!("select cast(count(*) as text) from ({sql})"))
            .await
    }
}

/// The task writes a member makes on a plain task, each read back.
async fn member_writes_tasks(f: &Fixture) {
    let (o, t, l, bare, project) = (f.owner, f.target, f.loose, f.bare, f.project);
    f.ok(
        o,
        &format!(r#"mutation {{ setIssueReady(issueId: "{t}", ready: true) {{ id }} }}"#),
    )
    .await;
    assert_eq!(f.issue_field(t, "ready").await, "1");
    f.ok(o, &format!(r#"mutation {{ updateIssue(id: "{t}", title: "Prune the apple trees", projectId: "{project}") {{ id }} }}"#)).await;
    assert_eq!(f.issue_field(t, "title").await, "Prune the apple trees");
    f.ok(
        o,
        &format!(r#"mutation {{ moveIssue(issueId: "{l}", status: "todo") {{ id }} }}"#),
    )
    .await;
    assert_eq!(f.issue_field(l, "status").await, "todo");
    f.ok(
        o,
        &format!(r#"mutation {{ planIssue(issueId: "{l}", planned: false) {{ id }} }}"#),
    )
    .await;
    assert_eq!(f.issue_field(l, "status").await, "backlog");
    f.ok(
        o,
        &format!(r#"mutation {{ addComment(issueId: "{t}", body: "Looks good") {{ id }} }}"#),
    )
    .await;
    assert_eq!(
        f.count("select 1 from comments where body = 'Looks good'")
            .await,
        "1"
    );
    f.ok(
        o,
        &format!(r#"mutation {{ clearRunCap(issueId: "{t}") {{ id }} }}"#),
    )
    .await;
    f.ok(
        o,
        &format!(r#"mutation {{ abandonIssue(issueId: "{l}", reason: "Not now") {{ id }} }}"#),
    )
    .await;
    assert_eq!(f.issue_field(l, "status").await, "cancelled");
    f.ok(
        o,
        &format!(r#"mutation {{ reopenIssue(issueId: "{l}") {{ id }} }}"#),
    )
    .await;
    assert_ne!(f.issue_field(l, "status").await, "cancelled");
    let review = "update issues set status = 'in_review' where id = ?";
    exec(&f.engine.db, review, &[bare]).await;
    f.ok(
        o,
        &format!(r#"mutation {{ mergeIssue(issueId: "{bare}") {{ id }} }}"#),
    )
    .await;
    assert_eq!(f.issue_field(bare, "status").await, "done");
    f.ok(
        o,
        &format!(r#"mutation {{ recheckPullRequest(issueId: "{t}") {{ id }} }}"#),
    )
    .await;
    assert_eq!(
        f.count("select 1 from runner_jobs where kind = 'watch_checks'")
            .await,
        "1"
    );
}

/// The link writes a member makes, each read back.
async fn member_writes_links(f: &Fixture) {
    let (o, p, s, l, t) = (f.owner, f.parent, f.sub, f.loose, f.target);
    let part_of = |id: Uuid| {
        format!(
            "select 1 from issue_links where kind = 'part_of' and issue_id = x'{}'",
            id.simple()
        )
    };
    let after = format!(
        "select 1 from issue_links where kind = 'after' and issue_id = x'{}'",
        t.simple()
    );
    let made = f.ok(o, &format!(r#"mutation {{ createSubTask(parentId: "{p}", title: "Water the hedge") {{ id }} }}"#)).await;
    let child: Uuid = made["createSubTask"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(f.count(&part_of(child)).await, "1");
    f.ok(o, &format!(r#"mutation {{ reorderSubTasks(parentId: "{p}", issueIds: ["{child}", "{s}"]) {{ id }} }}"#)).await;
    f.ok(
        o,
        &format!(
            r#"mutation {{ linkSubTask(parentId: "{p}", issueId: "{l}") {{ issue {{ id }} }} }}"#
        ),
    )
    .await;
    assert_eq!(f.count(&part_of(l)).await, "1");
    f.ok(
        o,
        &format!(r#"mutation {{ detachSubTask(issueId: "{l}") {{ id }} }}"#),
    )
    .await;
    assert_eq!(f.count(&part_of(l)).await, "0");
    f.ok(
        o,
        &format!(r#"mutation {{ addAfterLink(issueId: "{t}", afterId: "{l}") {{ id }} }}"#),
    )
    .await;
    assert_eq!(f.count(&after).await, "1");
    f.ok(
        o,
        &format!(r#"mutation {{ removeAfterLink(issueId: "{t}", afterId: "{l}") {{ id }} }}"#),
    )
    .await;
    assert_eq!(f.count(&after).await, "0");
}

/// `createIssue` by each of the three ids a member may give.
async fn member_files(f: &Fixture) {
    let (o, one, project, repo) = (f.owner, f.one, f.project, f.repo);
    for (by, title) in [
        (format!(r#"workspaceId: "{one}""#), "Filed by workspace"),
        (format!(r#"projectId: "{project}""#), "Filed by project"),
        (format!(r#"repoId: "{repo}""#), "Filed by repository"),
    ] {
        f.ok(
            o,
            &format!(r#"mutation {{ createIssue({by}, title: "{title}", body: "") {{ id }} }}"#),
        )
        .await;
        let filed = format!(
            "select 1 from issues where title = '{title}' and workspace_id = x'{}'",
            one.simple()
        );
        assert_eq!(f.count(&filed).await, "1", "{title}");
    }
}

#[tokio::test]
async fn a_member_is_let_through() {
    let f = fixture().await;
    member_writes_tasks(&f).await;
    member_writes_links(&f).await;
    member_files(&f).await;
}

/// The mutations that need a turn in a given state: a member gets past the
/// guard, and whatever the engine then says is not a guard's wording.
#[tokio::test]
async fn a_member_gets_past_the_guard_on_turn_mutations() {
    let f = fixture().await;
    let wanted = [
        "startRun",
        "cancelRun",
        "resumeIssue",
        "answerLumiQuestion",
        "passTurn",
        "requestChanges",
    ];
    let entries: Vec<Guarded> = all_guarded(&f)
        .into_iter()
        .filter(|entry| wanted.contains(&entry.name))
        .collect();
    assert_eq!(entries.len(), wanted.len());
    for entry in entries {
        if let Err(message) = f.ask(Some(f.owner), &entry.query).await {
            let guard = GUARD_WORDS.iter().any(|word| message.starts_with(word));
            assert!(
                !guard,
                "{} as a member was stopped by a guard: {message}",
                entry.name
            );
        }
    }
}

#[tokio::test]
async fn an_outsider_is_let_through_on_their_own_workspace() {
    let f = fixture().await;
    let own = f.own;
    let query = format!(r#"mutation {{ setIssueReady(issueId: "{own}", ready: true) {{ id }} }}"#);
    f.ok(f.outsider, &query).await;
    assert_eq!(f.issue_field(own, "ready").await, "1");
}

#[tokio::test]
async fn the_creator_of_a_workspace_is_its_owner() {
    let f = fixture().await;
    let creator = seed_person(&f.engine.db, f.one, "Ines", "owner").await;
    let made = f
        .ok(
            creator,
            r#"mutation { createWorkspace(name: "Allotment", prefix: "ALT") { id } }"#,
        )
        .await;
    let made: Uuid = made["createWorkspace"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let members = MemberService::new(&f.engine.db);
    assert_eq!(
        members.role(made, creator).await.unwrap().as_deref(),
        Some("owner")
    );
    assert_eq!(
        members.role(made, f.owner).await.unwrap().as_deref(),
        Some("owner")
    );
}

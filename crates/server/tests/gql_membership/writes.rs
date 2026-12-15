//! Acceptance tests for "Check workspace membership on milestone, memory,
//! artifact and repository writes in GraphQL" (piece 3 of the GraphQL
//! membership plan).
//!
//! The contract these tests fix:
//! - Every milestone, memory, artifact and repository write, and the
//!   `pullRequest(repoId, number)` query, asks whether the caller is a member
//!   of the workspace the named row belongs to.
//! - No `CurrentUser`: `sign in first`, before any row is read.
//! - A row in a workspace the caller is not a member of reads exactly like an
//!   id that does not exist: `no such milestone|memory|artifact|artifact
//!   file|repository|project|task: {id}`.
//! - A workspace id the caller is not a member of:
//!   `you are not a member of this workspace`.
//! - Guards run in a fixed order: the workspace, then project, milestone and
//!   task; `moveArtifact` checks the artifact, then the task, then the
//!   milestone.
//! - A refused call writes nothing; a member's call works as before.

use super::{guarded, Fixture, Guarded};
use hulahoop_server::services::{ArtifactService, MemoryService};
use uuid::Uuid;

const NOT_A_MEMBER: &str = "you are not a member of this workspace";

/// What `writes.rs` adds to the shared fixture.
struct Extra {
    /// A shared note of workspace one.
    note: Uuid,
    /// A file on the fixture's document artifact of workspace one.
    file: Uuid,
    /// A document artifact of workspace two, on the outsider's own task.
    theirs: Uuid,
}

async fn seed_extra(f: &Fixture) -> Extra {
    let db = &f.engine.db;
    let note = MemoryService::new(db)
        .create(
            f.one,
            "workspace",
            "",
            "fact",
            "The orchard gate sticks",
            "Lift it before you push.",
        )
        .await
        .unwrap()
        .id;
    let artifacts = ArtifactService::new(db);
    let file = artifacts
        .add_file(
            f.artifact,
            "rows.txt".into(),
            Some("text/plain".into()),
            b"Row one: three pear trees.",
        )
        .await
        .unwrap()
        .id;
    let theirs = artifacts
        .create_document(
            f.two,
            "Shed colours".into(),
            "notes".into(),
            "Green, or perhaps blue.".into(),
            Some(f.own),
            None,
            "Wren".into(),
            false,
        )
        .await
        .unwrap()
        .id;
    Extra { note, file, theirs }
}

impl Fixture {
    /// Everything a guarded write of this piece could change: milestones,
    /// notes, artifacts and their files, runner jobs and each task's milestone.
    async fn documents_snapshot(&self) -> Vec<String> {
        let reads = [
            "select coalesce(group_concat(row, '|'), '') from (select hex(id) || ':' || title || ':' || status || ':' || coalesce(hex(project_id), '-') as row from milestones order by id)",
            "select coalesce(group_concat(row, '|'), '') from (select hex(id) || ':' || title || ':' || body || ':' || kind || ':' || coalesce(archived_at, '-') as row from memories order by id)",
            "select coalesce(group_concat(row, '|'), '') from (select hex(id) || ':' || title || ':' || content || ':' || coalesce(hex(issue_id), '-') || ':' || coalesce(hex(milestone_id), '-') || ':' || coalesce(hex(project_id), '-') as row from artifacts order by id)",
            "select coalesce(group_concat(row, '|'), '') from (select hex(id) || ':' || hex(artifact_id) || ':' || filename as row from artifact_files order by id)",
            "select cast(count(*) as text) from runner_jobs",
            "select coalesce(group_concat(row, '|'), '') from (select hex(id) || ':' || coalesce(hex(milestone_id), '-') as row from issues order by id)",
        ];
        let mut out = Vec::new();
        for sql in reads {
            out.push(self.scalar(sql).await);
        }
        out
    }
}

fn m(call: String) -> String {
    format!("mutation {{ {call} }}")
}

/// The milestone writes, each naming a row of workspace one.
fn milestone_writes(f: &Fixture) -> Vec<Guarded> {
    let (one, two, project, milestone, target, own) =
        (f.one, f.two, f.project, f.milestone, f.target, f.own);
    vec![
        guarded(
            "createMilestone (workspaceId)",
            m(format!(
                r#"createMilestone(workspaceId: "{one}", title: "Harvest") {{ id }}"#
            )),
            NOT_A_MEMBER.into(),
        ),
        guarded(
            "createMilestone (projectId)",
            m(format!(
                r#"createMilestone(workspaceId: "{two}", projectId: "{project}", title: "Harvest") {{ id }}"#
            )),
            format!("no such project: {project}"),
        ),
        guarded(
            "updateMilestone",
            m(format!(
                r#"updateMilestone(id: "{milestone}", title: "Taken over") {{ id }}"#
            )),
            format!("no such milestone: {milestone}"),
        ),
        guarded(
            "setIssueMilestone (their task)",
            m(format!(
                r#"setIssueMilestone(issueId: "{target}", milestoneId: null) {{ id }}"#
            )),
            format!("no such task: {target}"),
        ),
        guarded(
            "setIssueMilestone (their milestone)",
            m(format!(
                r#"setIssueMilestone(issueId: "{own}", milestoneId: "{milestone}") {{ id }}"#
            )),
            format!("no such milestone: {milestone}"),
        ),
    ]
}

/// The note writes: one in workspace one, three on its shared note.
fn memory_writes(f: &Fixture, x: &Extra) -> Vec<Guarded> {
    let (one, note) = (f.one, x.note);
    let no_note = format!("no such memory: {note}");
    vec![
        guarded(
            "createMemory",
            m(format!(
                r#"createMemory(workspaceId: "{one}", scope: "workspace", kind: "fact", title: "Planted", body: "Planted note") {{ id }}"#
            )),
            NOT_A_MEMBER.into(),
        ),
        guarded(
            "updateMemory",
            m(format!(
                r#"updateMemory(id: "{note}", title: "Taken over") {{ id }}"#
            )),
            no_note.clone(),
        ),
        guarded(
            "archiveMemory",
            m(format!(
                r#"archiveMemory(id: "{note}", archived: true) {{ id }}"#
            )),
            no_note.clone(),
        ),
        guarded(
            "forgetMemory",
            m(format!(r#"forgetMemory(id: "{note}")"#)),
            no_note,
        ),
    ]
}

/// `createArtifact` and `createArtifactDocument`: into workspace one, then
/// into the outsider's own workspace with each id of workspace one in turn.
fn artifact_creates(f: &Fixture) -> Vec<Guarded> {
    let (one, two, project, milestone, target) = (f.one, f.two, f.project, f.milestone, f.target);
    let upload = |w: Uuid, more: String| {
        m(format!(
            r#"createArtifact(workspaceId: "{w}"{more}, filename: "seeds.txt", contentBase64: "U293IGluIE1hcmNoLg==") {{ id }}"#
        ))
    };
    let document = |w: Uuid, more: String| {
        m(format!(
            r#"createArtifactDocument(workspaceId: "{w}"{more}, title: "Planted", type: "notes", content: "Planted text") {{ id }}"#
        ))
    };
    vec![
        guarded(
            "createArtifact (workspaceId)",
            upload(one, String::new()),
            NOT_A_MEMBER.into(),
        ),
        guarded(
            "createArtifact (projectId)",
            upload(two, format!(r#", projectId: "{project}""#)),
            format!("no such project: {project}"),
        ),
        guarded(
            "createArtifact (milestoneId)",
            upload(two, format!(r#", milestoneId: "{milestone}""#)),
            format!("no such milestone: {milestone}"),
        ),
        guarded(
            "createArtifact (issueId)",
            upload(two, format!(r#", issueId: "{target}""#)),
            format!("no such task: {target}"),
        ),
        guarded(
            "createArtifactDocument (workspaceId)",
            document(one, String::new()),
            NOT_A_MEMBER.into(),
        ),
        guarded(
            "createArtifactDocument (milestoneId)",
            document(two, format!(r#", milestoneId: "{milestone}""#)),
            format!("no such milestone: {milestone}"),
        ),
        guarded(
            "createArtifactDocument (issueId)",
            document(two, format!(r#", issueId: "{target}""#)),
            format!("no such task: {target}"),
        ),
    ]
}

/// The writes on an existing artifact or file.
fn artifact_edits(f: &Fixture, x: &Extra) -> Vec<Guarded> {
    let (artifact, own, target, milestone) = (f.artifact, f.own, f.target, f.milestone);
    let (theirs, file) = (x.theirs, x.file);
    let no_artifact = format!("no such artifact: {artifact}");
    vec![
        guarded(
            "updateArtifact",
            m(format!(
                r#"updateArtifact(id: "{artifact}", title: "Taken over") {{ id }}"#
            )),
            no_artifact.clone(),
        ),
        guarded(
            "addArtifactFile",
            m(format!(
                r#"addArtifactFile(artifactId: "{artifact}", filename: "planted.txt", contentBase64: "UGxhbnRlZC4=") {{ id }}"#
            )),
            no_artifact.clone(),
        ),
        guarded(
            "moveArtifact (their artifact)",
            m(format!(
                r#"moveArtifact(id: "{artifact}", issueId: "{own}") {{ id }}"#
            )),
            no_artifact,
        ),
        guarded(
            "moveArtifact (their task)",
            m(format!(
                r#"moveArtifact(id: "{theirs}", issueId: "{target}") {{ id }}"#
            )),
            format!("no such task: {target}"),
        ),
        guarded(
            "moveArtifact (their milestone)",
            m(format!(
                r#"moveArtifact(id: "{theirs}", milestoneId: "{milestone}") {{ id }}"#
            )),
            format!("no such milestone: {milestone}"),
        ),
        guarded(
            "removeArtifactFile",
            m(format!(r#"removeArtifactFile(id: "{file}")"#)),
            format!("no such artifact file: {file}"),
        ),
    ]
}

/// The pull request writes, `fetchRepo` and the `pullRequest` query, each on
/// the repository of workspace one.
fn repo_calls(f: &Fixture) -> Vec<Guarded> {
    let r = f.repo;
    let no_repo = format!("no such repository: {r}");
    let calls = [
        (
            "addPullRequestComment",
            m(format!(
                r#"addPullRequestComment(repoId: "{r}", number: 7, path: "README.md", line: 1, side: RIGHT, body: "Planted") {{ __typename }}"#
            )),
        ),
        (
            "reviewPullRequest",
            m(format!(
                r#"reviewPullRequest(repoId: "{r}", number: 7, event: APPROVE) {{ __typename }}"#
            )),
        ),
        (
            "mergePullRequest",
            m(format!(
                r#"mergePullRequest(repoId: "{r}", number: 7, method: MERGE) {{ __typename }}"#
            )),
        ),
        (
            "rerunFailedChecks",
            m(format!(
                r#"rerunFailedChecks(repoId: "{r}", number: 7) {{ __typename }}"#
            )),
        ),
        (
            "updatePullRequestBranch",
            m(format!(
                r#"updatePullRequestBranch(repoId: "{r}", number: 7) {{ __typename }}"#
            )),
        ),
        (
            "deletePullRequestBranch",
            m(format!(
                r#"deletePullRequestBranch(repoId: "{r}", number: 7) {{ __typename }}"#
            )),
        ),
        ("fetchRepo", m(format!(r#"fetchRepo(id: "{r}") {{ id }}"#))),
        (
            "pullRequest",
            format!(r#"{{ pullRequest(repoId: "{r}", number: 7) {{ __typename }} }}"#),
        ),
    ];
    calls
        .into_iter()
        .map(|(name, query)| guarded(name, query, no_repo.clone()))
        .collect()
}

fn all_writes(f: &Fixture, x: &Extra) -> Vec<Guarded> {
    let mut all = milestone_writes(f);
    all.extend(memory_writes(f, x));
    all.extend(artifact_creates(f));
    all.extend(artifact_edits(f, x));
    all.extend(repo_calls(f));
    all
}

#[tokio::test]
async fn an_outsider_is_refused_and_nothing_is_written() {
    let f = super::fixture().await;
    let x = seed_extra(&f).await;
    let before = f.documents_snapshot().await;
    let all = all_writes(&f, &x);
    assert_eq!(
        all.len(),
        30,
        "5 milestone, 4 memory, 7 artifact creates, 6 artifact edits, 8 by repository"
    );
    for entry in all {
        let answer = f.ask(Some(f.outsider), &entry.query).await;
        assert_eq!(
            answer,
            Err(entry.refusal.clone()),
            "{} as the outsider",
            entry.name
        );
        assert_eq!(
            f.documents_snapshot().await,
            before,
            "{} as the outsider wrote something",
            entry.name
        );
    }
}

#[tokio::test]
async fn a_write_with_no_user_is_asked_to_sign_in() {
    let f = super::fixture().await;
    let x = seed_extra(&f).await;
    let before = f.documents_snapshot().await;
    for entry in all_writes(&f, &x) {
        let answer = f.ask(None, &entry.query).await;
        assert_eq!(
            answer,
            Err("sign in first".into()),
            "{} with no user",
            entry.name
        );
        assert_eq!(
            f.documents_snapshot().await,
            before,
            "{} with no user wrote something",
            entry.name
        );
    }
}

#[tokio::test]
async fn a_written_id_that_does_not_exist_reads_the_same() {
    let f = super::fixture().await;
    for user in [f.outsider, f.owner] {
        let id = Uuid::now_v7();
        let calls = [
            (
                m(format!(
                    r#"updateMilestone(id: "{id}", title: "Gone") {{ id }}"#
                )),
                format!("no such milestone: {id}"),
            ),
            (
                m(format!(
                    r#"updateArtifact(id: "{id}", title: "Gone") {{ id }}"#
                )),
                format!("no such artifact: {id}"),
            ),
            (
                m(format!(
                    r#"updateMemory(id: "{id}", title: "Gone") {{ id }}"#
                )),
                format!("no such memory: {id}"),
            ),
            (
                m(format!(r#"removeArtifactFile(id: "{id}")"#)),
                format!("no such artifact file: {id}"),
            ),
            (
                m(format!(r#"fetchRepo(id: "{id}") {{ id }}"#)),
                format!("no such repository: {id}"),
            ),
        ];
        for (query, refusal) in calls {
            assert_eq!(f.ask(Some(user), &query).await, Err(refusal), "{query}");
        }
    }
}

fn made_id(made: &serde_json::Value, field: &str) -> Uuid {
    made[field]["id"].as_str().unwrap().parse().unwrap()
}

/// A member creates a milestone and a note, and edits the note.
async fn member_writes_milestone_and_note(f: &Fixture) {
    let (o, one) = (f.owner, f.one);
    f.ok(
        o,
        &m(format!(
            r#"createMilestone(workspaceId: "{one}", title: "Autumn harvest") {{ id }}"#
        )),
    )
    .await;
    let mine = format!(
        "select 1 from milestones where title = 'Autumn harvest' and workspace_id = x'{}'",
        one.simple()
    );
    assert_eq!(f.count(&mine).await, "1");
    let made = f
        .ok(
            o,
            &m(format!(
                r#"createMemory(workspaceId: "{one}", scope: "workspace", kind: "fact", title: "Ladders live in the barn", body: "Two of them.") {{ id }}"#
            )),
        )
        .await;
    let note = made_id(&made, "createMemory");
    f.ok(
        o,
        &m(format!(
            r#"updateMemory(id: "{note}", title: "Ladders live in the shed") {{ id }}"#
        )),
    )
    .await;
    let edited = format!("select title from memories where id = x'{}'", note.simple());
    assert_eq!(f.scalar(&edited).await, "Ladders live in the shed");
}

/// A member makes a document on a task and adds and removes a file on it.
async fn member_writes_artifact(f: &Fixture) {
    let (o, one, t) = (f.owner, f.one, f.target);
    let made = f
        .ok(
            o,
            &m(format!(
                r#"createArtifactDocument(workspaceId: "{one}", issueId: "{t}", title: "Picking rota", type: "notes", content: "Mondays.") {{ id }}"#
            )),
        )
        .await;
    let document = made_id(&made, "createArtifactDocument");
    let added = f
        .ok(
            o,
            &m(format!(
                r#"addArtifactFile(artifactId: "{document}", filename: "rota.txt", contentBase64: "TW9uZGF5cy4=") {{ id }}"#
            )),
        )
        .await;
    let file = made_id(&added, "addArtifactFile");
    let row = format!(
        "select 1 from artifact_files where id = x'{}'",
        file.simple()
    );
    assert_eq!(f.count(&row).await, "1");
    f.ok(o, &m(format!(r#"removeArtifactFile(id: "{file}")"#)))
        .await;
    assert_eq!(f.count(&row).await, "0");
}

/// A member's `fetchRepo` queues one fetch.
async fn member_fetches(f: &Fixture) {
    let fetches = "select 1 from runner_jobs where kind = 'fetch'";
    let before: u32 = f.count(fetches).await.parse().unwrap();
    let repo = f.repo;
    f.ok(f.owner, &m(format!(r#"fetchRepo(id: "{repo}") {{ id }}"#)))
        .await;
    let after: u32 = f.count(fetches).await.parse().unwrap();
    assert_eq!(after, before + 1);
}

#[tokio::test]
async fn a_member_is_let_through_on_documents_and_repositories() {
    let f = super::fixture().await;
    member_writes_milestone_and_note(&f).await;
    member_writes_artifact(&f).await;
    member_fetches(&f).await;
}

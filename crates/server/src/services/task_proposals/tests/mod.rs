use super::*;
use crate::services::testing::TestDb;

/// A database with one agent, a task and a run of it on that task.
async fn working() -> (TestDb, Uuid, Uuid, Uuid, Uuid) {
    let (db, workspace) = TestDb::new("proposals").await;
    let (agent, issue, run) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let now = "2026-12-01T09:00:00+00:00";
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?, 'Reviewer','pi','model-x',?,?)")
        .bind(agent).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, status, created_at, updated_at) values (?,?, 'TSK-1',1,'Task','in_progress',?,?)")
        .bind(issue).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into runs (id, issue_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,1,'main','prompt','/tmp','running','model-x',?)")
        .bind(run).bind(issue).bind(agent).bind(now).execute(&db.pool).await.unwrap();
    (db, workspace, issue, run, agent)
}

fn proposed<'a>(
    workspace: Uuid,
    issue: Uuid,
    run: Uuid,
    agent: Uuid,
    title: &'a str,
) -> NewTaskProposal<'a> {
    NewTaskProposal {
        workspace_id: workspace,
        project_id: None,
        issue_id: issue,
        run_id: run,
        agent_id: agent,
        title,
        body: "what to do",
        reason: "seen while reviewing",
    }
}

#[tokio::test]
async fn a_proposal_is_open_until_one_person_decides() {
    let (db, workspace, issue, run, agent) = working().await;
    let proposals = TaskProposalService::new(&db);
    let person = Uuid::now_v7();

    let filed = proposals
        .create(proposed(workspace, issue, run, agent, "Retry the upload"))
        .await
        .unwrap();
    assert_eq!(filed.state, "open");
    assert_eq!(
        (filed.issue_id, filed.run_id, filed.agent_id),
        (Some(issue), Some(run), Some(agent))
    );
    assert_eq!(proposals.count_of_run(run).await.unwrap(), 1);
    assert_eq!(proposals.list(workspace, "open").await.unwrap().len(), 1);

    assert!(proposals
        .decide(filed.id, "dismissed", person)
        .await
        .unwrap());
    assert!(
        !proposals
            .decide(filed.id, "accepted", person)
            .await
            .unwrap(),
        "it is no longer open"
    );
    let decided = proposals.get(filed.id).await.unwrap();
    assert_eq!(
        (decided.state.as_str(), decided.decided_by),
        ("dismissed", Some(person))
    );
    assert!(decided.decided_at.is_some());
    assert!(proposals.list(workspace, "open").await.unwrap().is_empty());
    assert_eq!(
        proposals.list(workspace, "dismissed").await.unwrap().len(),
        1
    );
    assert!(proposals.find(Uuid::now_v7()).await.unwrap().is_none());
}

#[tokio::test]
async fn an_open_or_dismissed_proposal_of_the_same_title_still_stands() {
    let (db, workspace, issue, run, agent) = working().await;
    let proposals = TaskProposalService::new(&db);
    let person = Uuid::now_v7();
    let open = proposals
        .create(proposed(workspace, issue, run, agent, "Retry the upload"))
        .await
        .unwrap();
    let dismissed = proposals
        .create(proposed(workspace, issue, run, agent, "Rename the module"))
        .await
        .unwrap();
    let accepted = proposals
        .create(proposed(workspace, issue, run, agent, "Add a test"))
        .await
        .unwrap();
    proposals
        .decide(dismissed.id, "dismissed", person)
        .await
        .unwrap();
    proposals
        .decide(accepted.id, "accepted", person)
        .await
        .unwrap();

    let standing = |title: &'static str| {
        let proposals = TaskProposalService::new(&db);
        async move {
            proposals
                .standing(workspace, title)
                .await
                .unwrap()
                .map(|p| p.id)
        }
    };
    assert_eq!(
        standing("retry the UPLOAD").await,
        Some(open.id),
        "letters compared without case"
    );
    assert_eq!(standing("Rename the module").await, Some(dismissed.id));
    assert_eq!(
        standing("Add a test").await,
        None,
        "its task stands for it now"
    );
    assert_eq!(standing("Something new").await, None);
    assert_eq!(
        proposals
            .standing(Uuid::now_v7(), "Retry the upload")
            .await
            .unwrap()
            .map(|p| p.id),
        None,
        "another workspace's proposals do not count"
    );
}

#[tokio::test]
async fn an_acceptance_that_filed_no_task_can_be_taken_back() {
    let (db, workspace, issue, run, agent) = working().await;
    let proposals = TaskProposalService::new(&db);
    let person = Uuid::now_v7();
    let filed = proposals
        .create(proposed(workspace, issue, run, agent, "Retry the upload"))
        .await
        .unwrap();

    proposals
        .decide(filed.id, "accepted", person)
        .await
        .unwrap();
    proposals.reopen(filed.id).await.unwrap();
    let reopened = proposals.get(filed.id).await.unwrap();
    assert_eq!(
        (reopened.state.as_str(), reopened.decided_by),
        ("open", None)
    );

    proposals
        .decide(filed.id, "accepted", person)
        .await
        .unwrap();
    proposals.set_task(filed.id, issue).await.unwrap();
    proposals.reopen(filed.id).await.unwrap();
    assert_eq!(
        proposals.get(filed.id).await.unwrap().state,
        "accepted",
        "a task was filed: it stays accepted"
    );
}

/// What the Inbox reads a proposal by: the agent's name and the keys and
/// titles of the task it came from and the task it became.
#[tokio::test]
async fn a_listed_proposal_carries_its_agent_and_both_tasks() {
    let (db, workspace, issue, run, agent) = working().await;
    let proposals = TaskProposalService::new(&db);
    let filed = proposals
        .create(proposed(workspace, issue, run, agent, "Retry the upload"))
        .await
        .unwrap();

    let listed = proposals.listed(workspace, "open").await.unwrap();
    assert_eq!(listed.len(), 1);
    let one = &listed[0];
    assert_eq!(one.proposal.id, filed.id);
    assert_eq!(one.proposed_by.as_deref(), Some("Reviewer"));
    assert_eq!(
        (one.from_key.as_deref(), one.from_title.as_deref()),
        (Some("TSK-1"), Some("Task"))
    );
    assert_eq!(
        (one.task_key.as_deref(), one.task_title.as_deref()),
        (None, None)
    );

    let became = Uuid::now_v7();
    let now = "2026-12-02T09:00:00+00:00";
    sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, status, created_at, updated_at) values (?,?, 'TSK-2',2,'Retry the upload','backlog',?,?)")
        .bind(became).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    assert!(proposals
        .decide(filed.id, "accepted", Uuid::now_v7())
        .await
        .unwrap());
    proposals.set_task(filed.id, became).await.unwrap();

    assert!(proposals
        .listed(workspace, "open")
        .await
        .unwrap()
        .is_empty());
    let accepted = proposals.listed(workspace, "accepted").await.unwrap();
    assert_eq!(
        (
            accepted[0].task_key.as_deref(),
            accepted[0].task_title.as_deref()
        ),
        (Some("TSK-2"), Some("Retry the upload"))
    );
}

#[tokio::test]
async fn a_listed_proposal_whose_source_task_is_gone_names_none() {
    let (db, workspace, issue, run, agent) = working().await;
    let proposals = TaskProposalService::new(&db);
    let filed = proposals
        .create(proposed(workspace, issue, run, agent, "Retry the upload"))
        .await
        .unwrap();
    sqlx::query("update task_proposals set issue_id = null, agent_id = null where id = ?")
        .bind(filed.id)
        .execute(&db.pool)
        .await
        .unwrap();

    let listed = proposals.listed(workspace, "open").await.unwrap();
    assert_eq!(listed.len(), 1, "a proposal outlives its source task");
    assert_eq!(
        (
            listed[0].from_key.as_deref(),
            listed[0].from_title.as_deref()
        ),
        (None, None)
    );
    assert_eq!(listed[0].proposed_by, None);
}

/// The task panel's "proposed by" line: the proposal a task came from.
#[tokio::test]
async fn of_task_finds_the_proposal_a_task_came_from_and_none_for_another() {
    let (db, workspace, issue, run, agent) = working().await;
    let proposals = TaskProposalService::new(&db);
    let filed = proposals
        .create(proposed(workspace, issue, run, agent, "Retry the upload"))
        .await
        .unwrap();
    let became = Uuid::now_v7();
    let now = "2026-12-02T09:00:00+00:00";
    sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, status, created_at, updated_at) values (?,?, 'TSK-2',2,'Retry the upload','backlog',?,?)")
        .bind(became).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    proposals
        .decide(filed.id, "accepted", Uuid::now_v7())
        .await
        .unwrap();
    proposals.set_task(filed.id, became).await.unwrap();

    let origin = proposals
        .of_task(became)
        .await
        .unwrap()
        .expect("it came from a proposal");
    assert_eq!(origin.proposal.id, filed.id);
    assert_eq!(origin.from_key.as_deref(), Some("TSK-1"));
    assert_eq!(origin.proposed_by.as_deref(), Some("Reviewer"));
    assert!(
        proposals.of_task(issue).await.unwrap().is_none(),
        "an ordinary task"
    );
}

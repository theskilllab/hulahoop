//! What is an event: a new Inbox item, or a task that reached Done.

use super::*;
use crate::services::task_proposals::{NewTaskProposal, TaskProposalService};
use crate::services::IssueService;

#[tokio::test]
async fn each_kind_of_event_sends_one_message() {
    let world = world().await;
    let question = world.task("Ask").await;
    let stopped = world.task("Stop").await;
    let asked = world.task("Lumi asks").await;
    let review = world.task("Review").await;
    let done = world.task("Finish").await;
    world.observe().await;
    assert!(world.sends().is_empty(), "tasks in Backlog wait for nobody");

    world.block(question, Some("agent")).await;
    world.block(stopped, Some("server")).await;
    world.lumi_asks(asked).await;
    world
        .engine
        .move_to(review, IssueStatus::InReview)
        .await
        .unwrap();
    world.engine.move_to(done, IssueStatus::Done).await.unwrap();
    world.observe().await;

    let mut want = vec![
        ("question".to_string(), question.to_string()),
        ("stopped".to_string(), stopped.to_string()),
        ("ask".to_string(), format!("ask:{asked}")),
        ("review".to_string(), review.to_string()),
        ("done".to_string(), done.to_string()),
    ];
    want.sort();
    assert_eq!(world.sent(), want);
    for body in world.sends() {
        assert_eq!(body["badge"], 4, "four items wait now: {body}");
        assert_eq!(body["devices"][0]["token"], TOKEN_A);
    }

    world.observe().await;
    assert_eq!(
        world.sends().len(),
        5,
        "an item already seen is not sent again"
    );
}

#[tokio::test]
async fn a_task_that_moves_from_review_to_a_question_is_new_again() {
    let world = world().await;
    let task = world.task("Twice").await;
    world
        .engine
        .move_to(task, IssueStatus::InReview)
        .await
        .unwrap();
    world.observe().await;
    world.block(task, Some("agent")).await;
    world.observe().await;
    let kinds: Vec<String> = world.sent().into_iter().map(|(kind, _)| kind).collect();
    assert_eq!(kinds, ["question", "review"]);
}

#[tokio::test]
async fn a_cancelled_task_and_a_proposal_send_nothing() {
    let world = world().await;
    let cancelled = world.task("Drop it").await;
    let proposer = world.task("Proposes").await;
    world.observe().await;

    world
        .engine
        .move_to(cancelled, IssueStatus::Cancelled)
        .await
        .unwrap();
    world.propose(proposer).await;
    world.observe().await;
    assert!(world.requests().is_empty(), "{:?}", world.requests());
}

#[tokio::test]
async fn a_parent_in_review_through_its_sub_task_sends_one_review() {
    let world = world().await;
    let parent = world.task("Parent").await;
    let sub = world
        .engine
        .create_sub_task(parent, "The part with the pull request")
        .await
        .unwrap();
    world.observe().await;
    assert!(world.sends().is_empty(), "tasks in Backlog wait for nobody");

    world
        .engine
        .move_to(sub.id, IssueStatus::InReview)
        .await
        .unwrap();
    let parent_now = IssueService::new(&world.engine.db)
        .get(parent)
        .await
        .unwrap();
    assert_eq!(
        parent_now.status, "in_review",
        "the parent follows its sub-task"
    );
    world.observe().await;

    assert_eq!(world.sent(), [("review".to_string(), sub.id.to_string())]);
    let sends = world.sends();
    assert_eq!(sends.len(), 1, "{sends:?}");
    assert_eq!(sends[0]["badge"], 1, "one pull request waits: {}", sends[0]);
}

impl World {
    /// Files a proposal from a run of `task`, as `propose_task` does.
    async fn propose(&self, task: Uuid) {
        let (agent, run, now) = (Uuid::now_v7(), Uuid::now_v7(), Utc::now());
        let pool = &self.engine.db.pool;
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?, 'builder','pi','model-x',?,?)")
            .bind(agent).bind(self.workspace).bind(now).bind(now)
            .execute(pool).await.unwrap();
        sqlx::query("insert into runs (id, issue_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,1,'main','prompt','/tmp/none','running','model-x',?)")
            .bind(run).bind(task).bind(agent).bind(now)
            .execute(pool).await.unwrap();
        let proposal = NewTaskProposal {
            workspace_id: self.workspace,
            project_id: None,
            issue_id: task,
            run_id: run,
            agent_id: agent,
            title: "Tidy the parser",
            body: "It repeats itself.",
            reason: "Debt.",
        };
        TaskProposalService::new(&self.engine.db)
            .create(proposal)
            .await
            .unwrap();
    }
}

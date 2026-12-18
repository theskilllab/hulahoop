//! What each read of `ReviewService` returns, pinned with rows written by
//! hand so the times and the reviewers are known.

use super::*;
use crate::services::testing::TestDb;
use chrono::{Duration, TimeZone};

/// One task, two agents (a builder and a reviewer), and runs of each.
struct World {
    db: TestDb,
    issue: Uuid,
    reviewer: Uuid,
    builder: Uuid,
}

async fn world() -> World {
    let (db, workspace) = TestDb::new("reviews").await;
    let (reviewer, builder, issue) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let now = "2026-12-01T09:00:00+00:00";
    for (agent, name) in [(reviewer, "reviewer"), (builder, "builder")] {
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','model-x',?,?)")
            .bind(agent).bind(workspace).bind(name).bind(now).bind(now).execute(&db.pool).await.unwrap();
    }
    sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, status, created_at, updated_at) values (?,?, 'TSK-1',1,'Task','in_review',?,?)")
        .bind(issue).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    World {
        db,
        issue,
        reviewer,
        builder,
    }
}

impl World {
    async fn run(&self, agent: Uuid) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query("insert into runs (id, issue_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,1,'main','prompt','/tmp','succeeded','model-x','2026-12-01T10:00:00+00:00')")
            .bind(id).bind(self.issue).bind(agent)
            .execute(&self.db.pool).await.unwrap();
        id
    }

    /// A review written at `at`; `by` is `None` for a person's verdict.
    async fn review(&self, of: Uuid, by: Option<Uuid>, verdict: &str, at: DateTime<Utc>) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query("insert into reviews (id, issue_id, reviewed_run_id, reviewer_run_id, verdict, body, created_at) values (?,?,?,?,?,?,?)")
            .bind(id).bind(self.issue).bind(of).bind(by).bind(verdict)
            .bind(format!("{verdict} body"))
            .bind(at.to_rfc3339())
            .execute(&self.db.pool).await.unwrap();
        id
    }

    fn service(&self) -> ReviewService<'_> {
        ReviewService::new(&self.db)
    }
}

fn at(minute: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 1, 11, minute, 0).unwrap()
}

#[tokio::test]
async fn a_recorded_review_reads_back_with_its_reviewer() {
    let w = world().await;
    let (built, reviewing) = (w.run(w.builder).await, w.run(w.reviewer).await);
    w.service()
        .record(NewReview {
            issue_id: w.issue,
            reviewed_run_id: built,
            reviewer_run_id: reviewing,
            verdict: "approved",
            body: "looks right",
        })
        .await
        .unwrap();

    let of_run = w.service().of_run(built).await.unwrap();
    assert_eq!(of_run.len(), 1);
    assert_eq!(of_run[0].reviewer_run_id, Some(reviewing));
    assert_eq!(of_run[0].verdict, "approved");
    assert_eq!(of_run[0].body, "looks right");
    assert_eq!(of_run[0].issue_id, w.issue);
}

#[tokio::test]
async fn reviews_of_a_task_and_of_a_run_come_newest_first() {
    let w = world().await;
    let (built, other, reviewing) = (
        w.run(w.builder).await,
        w.run(w.builder).await,
        w.run(w.reviewer).await,
    );
    let old = w
        .review(built, Some(reviewing), "changes_requested", at(1))
        .await;
    let new = w.review(built, Some(reviewing), "approved", at(3)).await;
    let elsewhere = w.review(other, Some(reviewing), "approved", at(2)).await;

    let of_issue: Vec<Uuid> = w
        .service()
        .of_issue(w.issue)
        .await
        .unwrap()
        .iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(of_issue, vec![new, elsewhere, old]);
    let of_run: Vec<Uuid> = w
        .service()
        .of_run(built)
        .await
        .unwrap()
        .iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(of_run, vec![new, old]);
    assert_eq!(
        w.service()
            .latest_body_of_run(built)
            .await
            .unwrap()
            .as_deref(),
        Some("approved body")
    );
    assert_eq!(
        w.service().latest_body_of_run(reviewing).await.unwrap(),
        None
    );
}

#[tokio::test]
async fn a_run_reads_the_review_it_wrote_before_one_of_its_work() {
    let w = world().await;
    let (built, reviewing, later) = (
        w.run(w.builder).await,
        w.run(w.reviewer).await,
        w.run(w.reviewer).await,
    );
    let wrote = w
        .review(built, Some(reviewing), "changes_requested", at(1))
        .await;
    // A newer review of the reviewer's own run does not win over the one it wrote.
    w.review(reviewing, Some(later), "approved", at(5)).await;

    let read = w.service().by_or_of_run(reviewing).await.unwrap().unwrap();
    assert_eq!(read.id, wrote);
    let of_work = w.service().by_or_of_run(built).await.unwrap().unwrap();
    assert_eq!(of_work.id, wrote);
    assert!(w
        .service()
        .by_or_of_run(Uuid::now_v7())
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn the_previous_review_is_strictly_older_and_from_another_run_of_the_agent() {
    let w = world().await;
    let (built, first, second, now_running) = (
        w.run(w.builder).await,
        w.run(w.reviewer).await,
        w.run(w.reviewer).await,
        w.run(w.reviewer).await,
    );
    let older = w
        .review(built, Some(first), "changes_requested", at(1))
        .await;
    let newer = w
        .review(built, Some(second), "changes_requested", at(4))
        .await;
    w.review(built, Some(now_running), "approved", at(6)).await;
    w.review(built, None, "approved", at(5)).await;
    let by_builder = w.run(w.builder).await;
    w.review(built, Some(by_builder), "approved", at(5)).await;
    let service = w.service();
    let previous = |before| service.previous_by_agent(w.issue, w.reviewer, now_running, before);

    assert_eq!(previous(at(10)).await.unwrap().map(|r| r.id), Some(newer));
    // The bound is exclusive, compared on the stored text of the time.
    assert_eq!(previous(at(4)).await.unwrap().map(|r| r.id), Some(older));
    assert_eq!(
        previous(at(4) + Duration::seconds(1))
            .await
            .unwrap()
            .map(|r| r.id),
        Some(newer)
    );
    assert_eq!(previous(at(1)).await.unwrap().map(|r| r.id), None);
    let read = previous(at(10)).await.unwrap().unwrap();
    assert_eq!(read.created_at, at(4));
}

#[tokio::test]
async fn an_agents_verdict_is_its_newest_on_that_run() {
    let w = world().await;
    let (built, first, second, by_builder) = (
        w.run(w.builder).await,
        w.run(w.reviewer).await,
        w.run(w.reviewer).await,
        w.run(w.builder).await,
    );
    w.review(built, Some(first), "changes_requested", at(1))
        .await;
    w.review(built, Some(second), "approved", at(2)).await;
    w.review(built, Some(by_builder), "blocked", at(3)).await;
    w.review(built, None, "rejected", at(4)).await;

    let service = w.service();
    let verdict = |agent| service.verdict_by_agent(built, agent);
    assert_eq!(
        verdict(w.reviewer).await.unwrap().as_deref(),
        Some("approved")
    );
    assert_eq!(
        verdict(w.builder).await.unwrap().as_deref(),
        Some("blocked")
    );
    assert_eq!(verdict(Uuid::now_v7()).await.unwrap(), None);
}

#[tokio::test]
async fn a_persons_verdict_does_not_count_as_judged() {
    let w = world().await;
    let (built, reviewing) = (w.run(w.builder).await, w.run(w.reviewer).await);
    w.review(built, None, "approved", at(1)).await;

    assert!(!w.service().judged(built, None).await.unwrap());
    assert!(!w.service().judged(built, Some(w.reviewer)).await.unwrap());

    w.review(built, Some(reviewing), "approved", at(2)).await;
    assert!(w.service().judged(built, None).await.unwrap());
    assert!(w.service().judged(built, Some(w.reviewer)).await.unwrap());
    assert!(!w.service().judged(built, Some(w.builder)).await.unwrap());
    assert!(!w.service().judged(reviewing, None).await.unwrap());
}

#[tokio::test]
async fn the_newest_judgement_names_its_reviewer_or_none_for_a_person() {
    let w = world().await;
    let (built, reviewing) = (w.run(w.builder).await, w.run(w.reviewer).await);
    assert!(w.service().newest_judgement(built).await.unwrap().is_none());

    w.review(built, Some(reviewing), "changes_requested", at(1))
        .await;
    let by_agent = w.service().newest_judgement(built).await.unwrap().unwrap();
    assert_eq!(by_agent.verdict, "changes_requested");
    assert_eq!(by_agent.reviewer_run_id, Some(reviewing));
    assert_eq!(by_agent.reviewer_agent_id, Some(w.reviewer));

    w.review(built, None, "approved", at(2)).await;
    let by_person = w.service().newest_judgement(built).await.unwrap().unwrap();
    assert_eq!(by_person.verdict, "approved");
    assert_eq!(by_person.reviewer_run_id, None);
    assert_eq!(by_person.reviewer_agent_id, None);
}

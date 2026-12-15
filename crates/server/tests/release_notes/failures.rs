//! A writer that fails, answers badly, answers late or is asked too often:
//! the plan's test 9. The plain lines always stay.

use super::*;

/// The preview still shows the plain lines, and a failed writing saying `reason`.
async fn failed_with(f: &Fixture, reason: &str) {
    let preview = f.preview(&[]).await;
    assert_eq!(preview["notes"], PLAIN, "the plain lines stay");
    assert_eq!(preview["notesWriting"]["state"], "FAILED", "{preview}");
    assert_eq!(preview["notesWriting"]["written"], false);
    let given = preview["notesWriting"]["reason"]
        .as_str()
        .unwrap_or_default();
    assert!(given.contains(reason), "{given:?} does not say {reason:?}");
}

#[tokio::test]
async fn a_failed_an_empty_and_a_too_long_answer_leave_the_plain_lines() {
    let f = fixture(true).await;
    f.write(&[], false).await.unwrap();
    let job = f.claim().await;
    f.finish(job.id, json!({"error": "the harness stopped"}))
        .await;
    failed_with(&f, "the harness stopped").await;

    let again = f.write(&[], true).await.unwrap();
    assert_eq!(again["state"], "WRITING", "try again starts a new job");
    let job = f.claim().await;
    f.answer(job.id, "  \n ").await;
    failed_with(&f, "the writer answered with nothing").await;

    f.write(&[], true).await.unwrap();
    let job = f.claim().await;
    f.answer(job.id, &"Too long. ".repeat(2_001)).await;
    failed_with(&f, "the writer's answer was too long").await;
    assert_eq!(f.lumi_jobs().await, 3);
}

#[tokio::test]
async fn a_writing_left_for_fifteen_minutes_reads_failed_and_a_late_answer_changes_nothing() {
    let f = fixture(true).await;
    f.write(&[], false).await.unwrap();
    let late = f.claim().await;
    let then = (Utc::now() - Duration::minutes(16)).to_rfc3339();
    sqlx::query("update release_writings set started_at = ?")
        .bind(then)
        .execute(&f.engine.db.pool)
        .await
        .unwrap();
    failed_with(&f, "the writer took too long").await;

    f.write(&[], true).await.unwrap();
    assert_eq!(f.lumi_jobs().await, 2);
    f.answer(late.id, "A late answer from the first job.").await;
    let preview = f.preview(&[]).await;
    assert_eq!(preview["notes"], PLAIN, "a superseded job changes nothing");
    assert_eq!(preview["notesWriting"]["state"], "WRITING");

    let fresh = f.claim().await;
    f.answer(fresh.id, ANSWER).await;
    assert_eq!(f.preview(&[]).await["notes"], ANSWER);
}

#[tokio::test]
async fn asking_again_while_writing_queues_nothing() {
    let f = fixture(true).await;
    f.write(&[], false).await.unwrap();
    let again = f.write(&[], true).await.unwrap();
    assert_eq!(again["state"], "WRITING");
    assert_eq!(f.lumi_jobs().await, 1);
    assert_eq!(f.writings().await, 1);
}

#[tokio::test]
async fn the_thirteenth_writing_in_an_hour_is_refused() {
    let f = fixture(true).await;
    let now = now_rfc3339();
    for n in 0..12 {
        sqlx::query(
            "insert into release_writings (id, workspace_id, repo_id, input_key, task_count, status, notes, started_at, finished_at)
             values (?, ?, ?, ?, 1, 'ready', 'Written.', ?, ?)",
        )
        .bind(Uuid::now_v7()).bind(f.workspace).bind(f.repo)
        .bind(format!("earlier-set-{n}")).bind(&now).bind(&now)
        .execute(&f.engine.db.pool).await.unwrap();
    }
    let refused = f.write(&[], true).await.unwrap_err();
    assert_eq!(refused, TOO_MANY);
    assert_eq!(f.lumi_jobs().await, 0);

    let hour_ago = (Utc::now() - Duration::minutes(61)).to_rfc3339();
    sqlx::query("update release_writings set started_at = ? where input_key = 'earlier-set-0'")
        .bind(hour_ago)
        .execute(&f.engine.db.pool)
        .await
        .unwrap();
    let asked = f.write(&[], true).await.unwrap();
    assert_eq!(
        asked["state"], "WRITING",
        "an hour later one more may start"
    );
}

#[tokio::test]
async fn a_release_of_many_tasks_lists_two_hundred_and_caps_the_calls_at_sixty() {
    let f = fixture(true).await;
    let place = (f.workspace, f.project, f.repo);
    for number in 4..=250 {
        seed_task(
            &f.engine.db,
            place,
            number,
            &format!("Small change {number}"),
            5,
            None,
        )
        .await;
    }
    let asked = f.write(&[], false).await.unwrap();
    assert_eq!(asked["taskCount"], 250);
    let job = f.claim().await;
    let message = job.payload["message"].as_str().unwrap();
    let listed = message
        .lines()
        .filter(|line| line.starts_with("- EX-"))
        .count();
    assert_eq!(listed, 200, "{message}");
    assert!(
        message.contains("and 50 more tasks not listed"),
        "{message}"
    );
    assert!(message.contains("You may make at most 60 tool calls."));
    assert_eq!(job.payload["release_notes"]["max_calls"], 60);
    assert_eq!(
        job.payload["release_notes"]["tasks"]
            .as_array()
            .unwrap()
            .len(),
        250
    );
}

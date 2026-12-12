//! A repository whose base has no files: its fetch records the base, files
//! no onboarding task and lets ordinary tasks start; the first fetch that
//! finds files files the onboarding task as any first fetch does.

use super::onboarding::{world, Agents, World};
use crate::services::RunnerJobService;
use serde_json::{json, Value};
use uuid::Uuid;

impl World {
    /// The runner reports a finished fetch of the repository with `result`.
    async fn fetched_with(&self, result: Value) {
        let job = RunnerJobService::new(&self.engine.db)
            .queue(self.repo, None, "fetch", json!({}))
            .await
            .unwrap();
        sqlx::query("update runner_jobs set status = 'running' where id = ?")
            .bind(job)
            .execute(&self.engine.db.pool)
            .await
            .unwrap();
        self.engine.complete_job(job, result, None).await.unwrap();
    }

    /// A fetch that found the base with no files.
    async fn fetched_empty(&self) {
        self.fetched_with(json!({
            "base_revision": "e0e0e0", "compared_with": "", "readme_line": null, "empty": true,
        }))
        .await;
    }

    /// A fetch that found files on the base. Like the runner, it says which
    /// base it compared with: the one recorded.
    async fn fetched_files(&self) {
        let (recorded, ..) = self.repo_row().await;
        self.fetched_with(json!({
            "base_revision": "f1f1f1", "compared_with": recorded.unwrap_or_default(),
            "readme_line": null, "empty": false,
        }))
        .await;
    }

    /// The repository's stored base, fetch time, emptiness and description.
    async fn repo_row(&self) -> (Option<String>, Option<String>, bool, Option<String>) {
        sqlx::query_as(
            "select base_revision, fetched_at, base_empty, description from repos where id = ?",
        )
        .bind(self.repo)
        .fetch_one(&self.engine.db.pool)
        .await
        .unwrap()
    }
}

/// Done when "no onboarding task exists while the base branch has no files",
/// and the fetch itself completes: base and fetch time are recorded, and a
/// repository with no README and no GitHub description keeps a null
/// description, so a later README can still seed it.
#[tokio::test]
async fn an_empty_fetch_records_the_base_and_files_no_onboarding_task() {
    let w = world("empty-fetch", Agents::Both).await;
    w.fetched_empty().await;
    let (base, fetched_at, empty, description) = w.repo_row().await;
    assert_eq!(base.as_deref(), Some("e0e0e0"));
    assert!(fetched_at.is_some(), "the fetch time is recorded");
    assert!(empty, "the repository is recorded as empty");
    assert_eq!(
        description, None,
        "an empty seed does not lock the description"
    );
    assert_eq!(w.onboarding_tasks().await, Vec::<Uuid>::new());
}

/// A README that arrives later seeds the description the empty fetch left
/// open.
#[tokio::test]
async fn a_readme_added_later_seeds_the_description() {
    let w = world("empty-readme", Agents::Both).await;
    w.fetched_empty().await;
    w.fetched_with(json!({
        "base_revision": "f1f1f1", "compared_with": "", "readme_line": "The web site.", "empty": false,
    }))
    .await;
    let (_, _, _, description) = w.repo_row().await;
    assert_eq!(description.as_deref(), Some("The web site."));
}

/// Done when "a task started in that repository gets a checkout": the
/// onboarding gate does not hold an ordinary task in an empty repository.
#[tokio::test]
async fn an_ordinary_task_starts_in_an_empty_repository() {
    let w = world("empty-start", Agents::Both).await;
    w.fetched_empty().await;
    let feature = w.ordinary_task(2).await;
    w.engine
        .start_run(feature, Some(w.developer), None)
        .await
        .expect("an empty repository has nothing to onboard yet");
    assert!(w.live(feature).await.is_some(), "the task has a run");
}

/// Done when "one is made once it has [files]": the first fetch that finds
/// files clears the flag and files exactly one onboarding task.
#[tokio::test]
async fn the_first_fetch_with_files_files_one_onboarding_task() {
    let w = world("empty-then-files", Agents::Both).await;
    w.fetched_empty().await;
    w.fetched_files().await;
    let (base, _, empty, _) = w.repo_row().await;
    assert_eq!(base.as_deref(), Some("f1f1f1"));
    assert!(!empty, "the flag is cleared");
    let filed = w.onboarding_tasks().await;
    assert_eq!(filed.len(), 1, "{filed:?}");

    w.fetched_files().await;
    assert_eq!(
        w.onboarding_tasks().await,
        filed,
        "a second fetch files nothing"
    );
}

/// Once the repository has files and is being onboarded, an ordinary task
/// that has not started waits, as in any new repository.
#[tokio::test]
async fn after_files_arrive_a_new_task_waits_for_onboarding() {
    let w = world("empty-then-wait", Agents::Both).await;
    w.fetched_empty().await;
    w.fetched_files().await;
    let feature = w.ordinary_task(2).await;
    let refused = w
        .engine
        .start_run(feature, Some(w.developer), None)
        .await
        .expect_err("the repository is being onboarded");
    assert!(refused.to_string().contains("being onboarded"), "{refused}");
}

/// An older runner reports no `empty`: the fetch is treated as one with
/// files, exactly as today.
#[tokio::test]
async fn a_fetch_without_the_empty_field_onboards_as_today() {
    let w = world("empty-absent", Agents::Both).await;
    w.fetched_with(json!({"base_revision": "abc123", "compared_with": "", "readme_line": null}))
        .await;
    assert_eq!(w.onboarding_tasks().await.len(), 1);
    let (_, _, empty, _) = w.repo_row().await;
    assert!(!empty);
}

/// The startup backfill does not file a task for an empty repository.
#[tokio::test]
async fn onboard_fetched_skips_an_empty_repository() {
    let w = world("empty-backfill", Agents::Both).await;
    w.fetched_empty().await;
    w.engine.onboard_fetched().await.unwrap();
    assert_eq!(w.onboarding_tasks().await, Vec::<Uuid>::new());
}

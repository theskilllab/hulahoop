use super::*;
use crate::services::projects::NewProject;
use crate::services::testing::TestDb;
use crate::services::ProjectService;
use crate::tenancy::PROJECT_COLORS;
use std::time::Duration;
use tokio::time;

mod environment_backfill;
mod onboarding_migration;
mod recording;
mod recordings_backfill;
mod settings;
mod tool_folders;
mod tool_folders_migration;

/// An empty database with one project to attach repositories to.
async fn project() -> (TestDb, Uuid) {
    let (db, workspace_id) = TestDb::new("repos").await;
    let id = Uuid::now_v7();
    let mut tx = db.pool.begin().await.unwrap();
    ProjectService::create_in(
        &mut tx,
        NewProject {
            id,
            workspace_id,
            name: "Bali",
            prefix: "BAL",
            color: PROJECT_COLORS[0],
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    (db, id)
}

/// A running run of the agent `Developer` on the task `BAL-<number>` in
/// `repo`: what records a repository's environment and commands.
async fn run_in(db: &Db, repo: Uuid, number: i64) -> Uuid {
    let (workspace, project): (Uuid, Uuid) =
        sqlx::query_as("select p.workspace_id, p.id from repos r join projects p on p.id = r.project_id where r.id = ?")
            .bind(repo)
            .fetch_one(&db.pool)
            .await
            .unwrap();
    let (agent, issue, run) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let now = now_rfc3339();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?, ?, 'Developer', 'fake', 'fake', ?, ?)")
        .bind(agent).bind(workspace).bind(&now).bind(&now).execute(&db.pool).await.unwrap();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?, ?, ?, ?, ?, ?, 'Task', 'in_progress', ?, ?)")
        .bind(issue).bind(workspace).bind(project).bind(repo)
        .bind(format!("BAL-{number}")).bind(number).bind(&now).bind(&now)
        .execute(&db.pool).await.unwrap();
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?, ?, ?, ?, 1, 'main', 'prompt', '/tmp/none', 'running', 'fake', ?)")
        .bind(run).bind(issue).bind(repo).bind(agent).bind(&now)
        .execute(&db.pool).await.unwrap();
    run
}

/// A person of the local workspace, by the name the members list shows.
async fn person(db: &Db, name: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("insert into users (id, name, email, created_at) values (?, ?, null, ?)")
        .bind(id)
        .bind(name)
        .bind(now_rfc3339())
        .execute(&db.pool)
        .await
        .unwrap();
    id
}

async fn attach(db: &Db, project_id: Uuid, name: &str) -> Repo {
    let repos = RepoService::new(db);
    let id = repos
        .create(NewRepo {
            project_id,
            name,
            remote_url: "https://github.com/example/thing",
            vcs: "jj",
            base_bookmark: "main",
        })
        .await
        .unwrap();
    repos.get(id).await.unwrap()
}

#[tokio::test]
async fn a_project_has_a_sole_repository_only_while_it_has_one() {
    let (db, project) = project().await;
    let repos = RepoService::new(&db);
    assert_eq!(repos.sole_of(project).await.unwrap(), None);

    let first = attach(&db, project, "app").await;
    assert_eq!(repos.sole_of(project).await.unwrap(), Some(first.id));
    assert_eq!(first.contract, "nix+just");
    assert_eq!(first.base_bookmark, "main");

    let second = attach(&db, project, "extensions").await;
    assert_eq!(repos.sole_of(project).await.unwrap(), None);
    let ids: Vec<Uuid> = repos
        .of_project(project)
        .await
        .unwrap()
        .iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(ids, [first.id, second.id], "oldest first");
    assert_eq!(repos.with_remote().await.unwrap().len(), 2);
}

#[tokio::test]
async fn a_new_url_forgets_what_the_old_one_taught() {
    let (db, project) = project().await;
    let repos = RepoService::new(&db);
    let repo = attach(&db, project, "app").await;
    repos.record_fetch(repo.id, false, "", "abc").await.unwrap();
    let fetched = repos.get(repo.id).await.unwrap();
    assert_eq!(fetched.base_revision.as_deref(), Some("abc"));
    assert!(fetched.fetched_at.is_some());

    repos
        .set_remote(repo.id, "https://github.com/example/other")
        .await
        .unwrap();
    let moved = repos.get(repo.id).await.unwrap();
    assert_eq!(
        moved.remote_url.as_deref(),
        Some("https://github.com/example/other")
    );
    assert_eq!(moved.base_revision, None);
    assert!(moved.fetched_at.is_none());
}

#[tokio::test]
async fn a_fetch_never_takes_the_base_backwards() {
    let (db, project) = project().await;
    let repos = RepoService::new(&db);
    let repo = attach(&db, project, "app").await;
    repos.set_base_revision(repo.id, "landed").await.unwrap();

    // The fetch compared with an older base: the base changed meanwhile.
    repos
        .record_fetch(repo.id, false, "older", "fetched")
        .await
        .unwrap();
    assert_eq!(
        repos.get(repo.id).await.unwrap().base_revision.as_deref(),
        Some("landed")
    );
    // The mirror is behind the known base.
    repos
        .record_fetch(repo.id, true, "landed", "fetched")
        .await
        .unwrap();
    assert_eq!(
        repos.get(repo.id).await.unwrap().base_revision.as_deref(),
        Some("landed")
    );
    // Nothing changed meanwhile and the mirror is ahead: the base moves.
    repos
        .record_fetch(repo.id, false, "landed", "fetched")
        .await
        .unwrap();
    assert_eq!(
        repos.get(repo.id).await.unwrap().base_revision.as_deref(),
        Some("fetched")
    );
}

#[tokio::test]
async fn a_description_a_person_chose_is_not_seeded_over() {
    let (db, project) = project().await;
    let repos = RepoService::new(&db);
    let repo = attach(&db, project, "app").await;
    assert_eq!(repo.description, None);

    repos
        .seed_description(repo.id, "From the README")
        .await
        .unwrap();
    repos
        .seed_description(repo.id, "A later README")
        .await
        .unwrap();
    assert_eq!(
        repos.get(repo.id).await.unwrap().description.as_deref(),
        Some("From the README")
    );

    repos
        .set_description(repo.id, "  Ours,\n on two lines ")
        .await
        .unwrap();
    assert_eq!(
        repos.get(repo.id).await.unwrap().description.as_deref(),
        Some("Ours, on two lines")
    );
}

#[tokio::test]
async fn a_repository_removed_in_a_rolled_back_transaction_is_still_there() {
    let (db, project) = project().await;
    let repo = attach(&db, project, "app").await;
    let mut tx = db.pool.begin().await.unwrap();
    RepoService::delete_in(&mut tx, repo.id).await.unwrap();
    tx.rollback().await.unwrap();
    assert!(RepoService::new(&db).find(repo.id).await.unwrap().is_some());
}

#[tokio::test]
async fn a_lock_has_one_holder_and_a_new_one_replaces_it() {
    let (db, project_id) = project().await;
    let repos = RepoService::new(&db);
    let repo = attach(&db, project_id, "app").await;
    assert_eq!(repos.lock(repo.id).await.unwrap(), None);

    repos
        .set_lock(
            repo.id,
            "runner-a",
            "2026-12-01T10:00:00+00:00",
            "2026-12-01T10:10:00+00:00",
        )
        .await
        .unwrap();
    repos
        .set_lock(
            repo.id,
            "runner-b",
            "2026-12-01T10:05:00+00:00",
            "2026-12-01T10:15:00+00:00",
        )
        .await
        .unwrap();
    assert_eq!(
        repos.lock(repo.id).await.unwrap(),
        Some((
            "runner-b".to_string(),
            "2026-12-01T10:15:00+00:00".to_string()
        ))
    );

    repos.unlock(repo.id).await.unwrap();
    assert_eq!(repos.lock(repo.id).await.unwrap(), None);
}

#[tokio::test]
async fn a_workspace_lists_its_repositories_oldest_first_for_lumi() {
    let (db, project_id) = project().await;
    let repos = RepoService::new(&db);
    let workspace: Uuid = sqlx::query_scalar("select workspace_id from projects where id = ?")
        .bind(project_id)
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(repos.oldest_in_workspace(workspace).await.unwrap(), None);

    let first = attach(&db, project_id, "app").await;
    time::sleep(Duration::from_millis(5)).await;
    let second = attach(&db, project_id, "docs").await;

    assert_eq!(
        repos.oldest_in_workspace(workspace).await.unwrap(),
        Some(first.id)
    );
    let mut all = repos.ids_in_workspace(workspace).await.unwrap();
    all.sort();
    let mut expected = vec![first.id, second.id];
    expected.sort();
    assert_eq!(all, expected);
    assert!(repos
        .ids_in_workspace(Uuid::now_v7())
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn a_probe_is_kept_per_agent_and_repository_until_the_agent_changes() {
    let (db, project_id) = project().await;
    let agents = crate::services::AgentService::new(&db);
    let repo = attach(&db, project_id, "app").await;
    let agent = Uuid::now_v7();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) select ?, workspace_id, 'builder', 'pi', 'model-x', created_at, created_at from projects where id = ?")
        .bind(agent)
        .bind(project_id)
        .execute(&db.pool)
        .await
        .unwrap();
    assert_eq!(agents.preflight(agent, repo.id).await.unwrap(), None);

    agents
        .record_preflight(agent, repo.id, false, "no such command")
        .await
        .unwrap();
    agents
        .record_preflight(agent, repo.id, true, "ok")
        .await
        .unwrap();
    assert_eq!(
        agents.preflight(agent, repo.id).await.unwrap(),
        Some((1, Some("ok".to_string())))
    );

    agents.forget_preflights(agent).await.unwrap();
    assert_eq!(agents.preflight(agent, repo.id).await.unwrap(), None);
}

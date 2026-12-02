use super::*;
use crate::services::projects::NewProject;
use crate::services::ProjectService;
use crate::tenancy::PROJECT_COLORS;
use std::env;

/// An empty database with one project to attach repositories to.
async fn project() -> (Db, Uuid) {
    let directory = env::temp_dir().join(format!("hulahoop-repos-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace_id = db.seed_local().await.unwrap();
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

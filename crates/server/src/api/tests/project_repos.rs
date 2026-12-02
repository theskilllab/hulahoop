use super::{build_job_spec, build_run_spec};
use crate::db::Db;
use crate::engine::Engine;
use crate::model::{Run, RunnerJob};
use chrono::{Duration, Utc};
use hulahoop_core::contract::{mirror_dir, reference_dir};
use serde_json::Value;
use uuid::Uuid;

/// A workspace with project "Shop" (repositories `api`, described, and
/// `web`, never described) and project "Other" (one repository, `other`).
struct Fixture {
    directory: std::path::PathBuf,
    engine: Engine,
    workspace: Uuid,
    agent: Uuid,
    shop: Uuid,
    api: Uuid,
    web: Uuid,
    other_project: Uuid,
    other: Uuid,
}

async fn fixture(tag: &str) -> Fixture {
    let directory =
        std::env::temp_dir().join(format!("hulahoop-project-repos-{tag}-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    let (shop, other_project, agent) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let (api, web, other) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now() - Duration::minutes(10);
    for (id, name) in [(shop, "Shop"), (other_project, "Other")] {
        sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?,?,?)")
            .bind(id)
            .bind(workspace)
            .bind(name)
            .bind(now)
            .execute(&db.pool)
            .await
            .unwrap();
    }
    // `web` is linked after `api`, so the list is ordered api, web.
    for (minute, id, project, name, description) in [
        (0, api, shop, "api", Some("The billing API.")),
        (1, web, shop, "web", None),
        (2, other, other_project, "other", Some("Somebody else's.")),
    ] {
        sqlx::query("insert into repos (id, project_id, name, remote_url, base_bookmark, contract_version, description, created_at) values (?,?,?,?, 'main','1',?,?)")
                .bind(id).bind(project).bind(name).bind(format!("/srv/{name}"))
                .bind(description).bind(now + Duration::minutes(minute))
                .execute(&db.pool).await.unwrap();
    }
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?, 'builder','pi','opencode-go/model-x',?,?)")
            .bind(agent).bind(workspace).bind(now).bind(now).execute(&db.pool).await.unwrap();
    let engine = Engine::new(db);
    engine.set_agent_key("opencode-go", "k").await.unwrap();
    Fixture {
        directory,
        engine,
        workspace,
        agent,
        shop,
        api,
        web,
        other_project,
        other,
    }
}

/// A running run of a new task in `project`, working in `repo` (or none).
async fn run_in(fixture: &Fixture, project: Uuid, repo: Option<Uuid>) -> Run {
    let (issue, run_id) = (Uuid::now_v7(), Uuid::now_v7());
    let now = Utc::now() - Duration::minutes(5);
    let pool = &fixture.engine.db.pool;
    let number: i64 = sqlx::query_scalar("select count(*) + 1 from issues")
        .fetch_one(pool)
        .await
        .unwrap();
    sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, created_at, updated_at) values (?,?,?,?,?,?,'Task','in_progress',?,?)")
            .bind(issue).bind(fixture.workspace).bind(project).bind(repo)
            .bind(format!("PRJ-{number}")).bind(number)
            .bind(now).bind(now).execute(pool).await.unwrap();
    let artifacts = fixture.directory.join(format!("artifacts-{run_id}"));
    std::fs::create_dir_all(&artifacts).unwrap();
    sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, created_at) values (?,?,?,?,1,'main','prompt',?,'running','opencode-go/model-x',?)")
            .bind(run_id).bind(issue).bind(repo).bind(fixture.agent)
            .bind(artifacts.to_string_lossy().to_string()).bind(now)
            .execute(pool).await.unwrap();
    sqlx::query_as("select * from runs where id = ?")
        .bind(run_id)
        .fetch_one(pool)
        .await
        .unwrap()
}

/// The claim spec, and the `input.json` it wrote.
async fn claim(fixture: &Fixture, run: &Run) -> (Value, Value) {
    let spec = build_run_spec(&fixture.engine, run).await.unwrap();
    let input: Value = serde_json::from_str(
        &std::fs::read_to_string(spec["input_path"].as_str().unwrap()).unwrap(),
    )
    .unwrap();
    (spec, input)
}

fn names(list: &Value) -> Vec<String> {
    list.as_array()
        .unwrap_or_else(|| panic!("project_repos is not a list: {list}"))
        .iter()
        .map(|entry| entry["name"].as_str().unwrap().to_string())
        .collect()
}

fn is_empty_list(value: &Value) -> bool {
    value.is_null() || value.as_array().is_some_and(Vec::is_empty)
}

/// Done when: `project_repos` lists both repositories of a two-repository
/// project with their descriptions. The runner is told where each mirror
/// is; the agent is told where each reference copy is, and which is its own.
#[tokio::test]
async fn a_two_repository_project_lists_both_in_the_spec_and_the_input() {
    let fixture = fixture("two").await;
    let run = run_in(&fixture, fixture.shop, Some(fixture.api)).await;
    let (spec, input) = claim(&fixture, &run).await;
    let data_dir = &fixture.engine.db.data_dir;

    // The envelope: enough for the runner to fetch each mirror.
    let listed = &spec["project_repos"];
    assert_eq!(names(listed), ["api", "web"]);
    for (entry, id) in listed
        .as_array()
        .unwrap()
        .iter()
        .zip([fixture.api, fixture.web])
    {
        assert_eq!(entry["repo_id"], id.to_string());
        assert_eq!(
            entry["repo_path"].as_str().unwrap(),
            mirror_dir(data_dir, &id).to_string_lossy(),
            "repo_path is not the mirror under mirrors/"
        );
        assert_eq!(entry["base_bookmark"], "main");
        assert!(entry.get("clone_url").is_some(), "{entry}");
        assert!(entry.get("clone_token").is_some(), "{entry}");
    }
    assert_eq!(listed[0]["clone_url"], "/srv/api");
    assert_eq!(listed[1]["clone_url"], "/srv/web");
    let own: Vec<bool> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["own"].as_bool().unwrap())
        .collect();
    assert_eq!(own, [true, false], "exactly the run's repository is own");

    // input.json: what the agent reads.
    let listed = &input["project_repos"];
    assert_eq!(names(listed), ["api", "web"]);
    let entries = listed.as_array().unwrap();
    assert_eq!(entries[0]["description"], "The billing API.");
    assert_eq!(entries[1]["description"], "");
    for (entry, id) in entries.iter().zip([fixture.api, fixture.web]) {
        assert_eq!(
            entry["path"].as_str().unwrap(),
            reference_dir(data_dir, &id).to_string_lossy(),
            "path is not the reference copy under reference/"
        );
        assert_eq!(entry["base_bookmark"], "main");
    }
    assert_eq!(entries[0]["own"], true);
    assert_eq!(entries[1]["own"], false);

    let _ = std::fs::remove_dir_all(&fixture.directory);
}

/// Only repositories of the run's own project are shown.
#[tokio::test]
async fn a_repository_of_another_project_never_appears() {
    let fixture = fixture("other").await;
    for run in [
        run_in(&fixture, fixture.shop, Some(fixture.web)).await,
        run_in(&fixture, fixture.shop, Some(fixture.api)).await,
    ] {
        let (spec, input) = claim(&fixture, &run).await;
        for listed in [&spec["project_repos"], &input["project_repos"]] {
            let names = names(listed);
            assert!(!names.contains(&"other".to_string()), "{names:?}");
            assert_eq!(names.len(), 2);
        }
        assert!(!spec["project_repos"]
            .to_string()
            .contains(&fixture.other.to_string()));
        assert!(!input["project_repos"]
            .to_string()
            .contains(&fixture.other.to_string()));
    }
    let _ = std::fs::remove_dir_all(&fixture.directory);
}

/// A project with one repository gets no reference copy and behaves as today.
#[tokio::test]
async fn a_one_repository_project_lists_nothing() {
    let fixture = fixture("one").await;
    let run = run_in(&fixture, fixture.other_project, Some(fixture.other)).await;
    let (spec, input) = claim(&fixture, &run).await;
    assert!(
        spec["project_repos"].as_array().is_some_and(Vec::is_empty),
        "the envelope's project_repos is not an empty list: {}",
        spec["project_repos"]
    );
    assert!(
        is_empty_list(&input["project_repos"]),
        "input.json lists {}",
        input["project_repos"]
    );
    let _ = std::fs::remove_dir_all(&fixture.directory);
}

/// A repo-less run of a multi-repository project gets the list too, with no
/// entry marked own.
#[tokio::test]
async fn a_repo_less_run_of_the_project_gets_the_list_with_nothing_own() {
    let fixture = fixture("repo-less").await;
    let run = run_in(&fixture, fixture.shop, None).await;
    let (spec, input) = claim(&fixture, &run).await;
    for listed in [&spec["project_repos"], &input["project_repos"]] {
        assert_eq!(names(listed), ["api", "web"]);
        assert!(listed
            .as_array()
            .unwrap()
            .iter()
            .all(|entry| entry["own"] == false));
    }
    let _ = std::fs::remove_dir_all(&fixture.directory);
}

async fn fetch_job(fixture: &Fixture, repo: Uuid) -> RunnerJob {
    let pool = &fixture.engine.db.pool;
    let id = Uuid::now_v7();
    sqlx::query("insert into runner_jobs (id, repo_id, kind, payload, status, created_at) values (?,?, 'fetch','{}','running',?)")
            .bind(id).bind(repo).bind(Utc::now())
            .execute(pool).await.unwrap();
    sqlx::query_as("select * from runner_jobs where id = ?")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

/// A fetch keeps a reference copy only for a repository whose project has
/// two or more repositories.
#[tokio::test]
async fn a_fetch_job_is_told_whether_to_keep_a_reference_copy() {
    let fixture = fixture("job").await;
    for (repo, expected) in [
        (fixture.api, true),
        (fixture.web, true),
        (fixture.other, false),
    ] {
        let job = fetch_job(&fixture, repo).await;
        let spec = build_job_spec(&fixture.engine, &job).await.unwrap();
        assert_eq!(
            spec["reference"],
            Value::Bool(expected),
            "reference for {repo}: {}",
            spec["reference"]
        );
    }
    let _ = std::fs::remove_dir_all(&fixture.directory);
}

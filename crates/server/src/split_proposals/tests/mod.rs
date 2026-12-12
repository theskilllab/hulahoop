use super::record::{checked_entries, Context, ProposedEntry};
use super::*;
use crate::services::testing::TestDb;
use crate::services::IssueService;
use chrono::Utc;

mod question;
mod repeat;

fn repo(name: &str) -> Repo {
    Repo {
        id: Uuid::now_v7(),
        project_id: Uuid::now_v7(),
        name: name.into(),
        remote_url: None,
        vcs: "jj".into(),
        base_revision: None,
        base_bookmark: "main".into(),
        contract: String::new(),
        contract_version: "1".into(),
        fetched_at: None,
        created_at: Utc::now(),
        description: None,
        environment: None,
        setup_command: String::new(),
        format_command: String::new(),
        command_files: String::new(),
        commands_recorded_at: None,
        cache_variables: String::new(),
        onboarded_at: None,
        base_empty: false,
    }
}

/// A bare task, as stored.
async fn task(key: &str, status: &str) -> Issue {
    let (db, workspace) = TestDb::new("split-proposals").await;
    let id = Uuid::now_v7();
    let at = "2026-12-01T10:00:00+00:00";
    sqlx::query("insert into issues (id, workspace_id, issue_key, number, title, status, created_at, updated_at) values (?,?,?,1,'Store the plus sign',?,?,?)")
        .bind(id).bind(workspace).bind(key).bind(status).bind(at).bind(at)
        .execute(&db.pool).await.unwrap();
    IssueService::new(&db).get(id).await.unwrap()
}

fn part(title: &str, repository: Option<&str>, after: Option<&str>) -> ProposedEntry {
    ProposedEntry {
        title: title.into(),
        plan: format!("Do {title}."),
        repository: repository.map(Into::into),
        after: after.map(Into::into),
    }
}

#[tokio::test]
async fn every_refusal_says_why() {
    let repos = [repo("api"), repo("web")];
    let started = task("SHP-4", "in_progress").await;
    let kept = [started];
    let context = Context {
        repos: &repos,
        kept: &kept,
        has_sub_tasks: true,
    };
    let fresh = Context {
        kept: &[],
        has_sub_tasks: false,
        ..context
    };
    let too_many: Vec<ProposedEntry> = (0..8)
        .map(|i| part(&format!("P{i}"), Some("api"), None))
        .collect();
    let cases: Vec<(&Context, Vec<ProposedEntry>, &str)> = vec![
        (&fresh, vec![part("Only", Some("api"), None)], "at least 2"),
        (&context, vec![], "at least 1"),
        (&context, too_many, "at most 7"),
        (
            &fresh,
            vec![part(" ", Some("api"), None), part("B", Some("api"), None)],
            "title",
        ),
        (
            &fresh,
            vec![
                part("A", Some("mobile"), None),
                part("B", Some("api"), None),
            ],
            "api, web",
        ),
        (
            &fresh,
            vec![part("A", None, None), part("B", Some("api"), None)],
            "needs its repository",
        ),
        (
            &fresh,
            vec![
                part("A", Some("api"), Some("1")),
                part("B", Some("api"), None),
            ],
            "earlier",
        ),
        (
            &fresh,
            vec![
                part("A", Some("api"), None),
                part("B", Some("web"), Some("SHP-4")),
            ],
            "SHP-4",
        ),
    ];
    for (context, entries, says) in cases {
        let refusal = checked_entries(context, &entries)
            .expect_err(says)
            .to_string();
        assert!(refusal.contains(says), "{says}: {refusal}");
    }
    let mut empty_plan = part("A", Some("api"), None);
    empty_plan.plan = "  ".into();
    let refusal = checked_entries(&fresh, &[empty_plan, part("B", Some("api"), None)]).unwrap_err();
    assert!(refusal.to_string().contains("plan"), "{refusal}");
}

#[tokio::test]
async fn entries_name_their_repository_and_what_they_start_after() {
    let repos = [repo("api"), repo("web")];
    let started = task("SHP-4", "in_progress").await;
    let kept = [started.clone()];
    let context = Context {
        repos: &repos,
        kept: &kept,
        has_sub_tasks: true,
    };
    let entries = checked_entries(
        &context,
        &[
            part("A", Some("API"), None),
            part("B", Some("web"), Some("1, shp-4, 1")),
        ],
    )
    .unwrap();
    assert_eq!(entries[0].repo_id, Some(repos[0].id));
    assert_eq!(
        entries[1].after,
        vec![
            After::Position { position: 1 },
            After::Task { task: started.id }
        ]
    );
    let only = [repo("solo")];
    let single = Context {
        repos: &only,
        kept: &[],
        has_sub_tasks: false,
    };
    let entries =
        checked_entries(&single, &[part("A", None, None), part("B", None, None)]).unwrap();
    assert!(entries
        .iter()
        .all(|entry| entry.repo_id == Some(only[0].id)));
}

#[tokio::test]
async fn the_old_shape_of_a_repository_split_reads_as_the_new_one() {
    let issue = task("SHP-1", "todo").await;
    let (api, web) = (repo("api"), repo("web"));
    let old = json_old(web.id);
    let decoded = decode(&old, &issue, Some((&api, "The work starts there."))).unwrap();
    assert_eq!(decoded.from, "choose_repository");
    assert_eq!(decoded.reason, "The work starts there.");
    let titles: Vec<&str> = decoded.entries.iter().map(|e| e.title.as_str()).collect();
    assert_eq!(titles, vec!["Web part", "Store the plus sign (api)"]);
    assert_eq!(decoded.entries[0].repo_id, Some(web.id));
    assert!(decoded.entries[0].after.is_empty());
    assert_eq!(
        decoded.entries[1].after,
        vec![After::Position { position: 1 }]
    );
    assert!(decoded.entries[1].plan.contains("SHP-1"));

    let now = serde_json::to_string(&decoded).unwrap();
    assert_eq!(decode(&now, &issue, None).unwrap(), decoded);
    assert!(
        decode(&old, &issue, None).is_err(),
        "the old shape needs the choice"
    );
}

fn json_old(web: Uuid) -> String {
    serde_json::json!({"others": [{"repo_id": web, "title": "Web part", "plan": "Do the web.", "merge": "before"}]})
        .to_string()
}

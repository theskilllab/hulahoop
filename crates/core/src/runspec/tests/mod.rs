use super::*;
use std::{env, fs};

fn spec(body: &str) -> RunSpec {
    RunSpec {
        run_id: Uuid::nil(),
        issue_id: Uuid::nil(),
        attempt: 1,
        issue: IssueInput {
            title: "Add multiplication".into(),
            body: body.into(),
            priority: "high".into(),
        },
        repo: Some(RepoInput {
            name: "fixture".into(),
            base_bookmark: "main".into(),
        }),
        checkout: CheckoutInput {
            path: "/tmp/checkout".into(),
            base_bookmark: "main".into(),
        },
        parent: None,
        previous_review: None,
        blocked_answer: None,
        returned: None,
        limits: Limits::default(),
        skills: vec![],
        memories: vec![],
        files: vec![FileInput {
            id: Uuid::nil(),
            title: "Spec".into(),
            filename: "spec.md".into(),
            path: "/tmp/artifacts/spec.md".into(),
        }],
        project_files: vec![],
        comments: vec![CommentInput {
            author: "you".into(),
            body: "Please keep the API stable.".into(),
            created_at: "2026-01-01T00:00:00Z".into(),
        }],
        plan: None,
        pull_request: None,
        project_repos: vec![],
        part_of: None,
        sub_tasks: vec![],
        started_by: None,
    }
}

fn plan(content: String) -> PlanInput {
    PlanInput {
        id: Uuid::nil(),
        title: "Plan".into(),
        author: "Architect".into(),
        updated_at: "2026-01-01T00:00:00Z".into(),
        content,
    }
}

#[test]
fn round_trips_through_a_file() {
    let dir = env::temp_dir().join(format!("hulahoop-spec-{}", Uuid::now_v7()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("input.json");
    let original = spec("body");
    original.write(&path).unwrap();
    assert_eq!(RunSpec::read(&path).unwrap(), original);
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_repo_less_spec_round_trips_with_no_repository() {
    let dir = env::temp_dir().join(format!("hulahoop-spec-{}", Uuid::now_v7()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("input.json");
    let mut original = spec("body");
    original.repo = None;
    original.write(&path).unwrap();
    let raw: serde_json::Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert!(raw["repo"].is_null());
    assert_eq!(RunSpec::read(&path).unwrap(), original);
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn oversized_bodies_are_truncated_and_marked() {
    let big = "x".repeat(MAX_TEXT_BYTES * 2);
    let trimmed = spec(&big).truncate_text();
    assert!(trimmed.issue.body.len() <= MAX_TEXT_BYTES + 64);
    assert!(trimmed.issue.body.contains("truncated at"));
}

#[test]
fn long_comments_are_cut_shorter_than_bodies() {
    let mut long = spec("body");
    long.comments[0].body = "y".repeat(MAX_COMMENT_BYTES * 3);
    let trimmed = long.truncate_text();
    assert!(trimmed.comments[0].body.len() <= MAX_COMMENT_BYTES + 64);
    assert!(trimmed.comments[0].body.contains("truncated at"));
}

#[test]
fn a_previous_review_round_trips_and_is_truncated() {
    let mut original = spec("body");
    original.previous_review = Some(PreviousReview {
        verdict: "changes_requested".into(),
        body: "z".repeat(MAX_TEXT_BYTES * 2),
        handover: "h".repeat(MAX_TEXT_BYTES * 2),
    });
    let trimmed = original.truncate_text();
    let previous = trimmed.previous_review.unwrap();
    assert_eq!(previous.verdict, "changes_requested");
    assert!(previous.body.len() <= MAX_TEXT_BYTES + 64);
    assert!(previous.body.contains("truncated at"));
    assert!(previous.handover.len() <= MAX_TEXT_BYTES + 64);
    assert!(previous.handover.contains("truncated at"));
}

#[test]
fn an_old_input_without_a_previous_review_still_reads() {
    let mut value = serde_json::to_value(spec("body")).unwrap();
    value.as_object_mut().unwrap().remove("previous_review");
    let read: RunSpec = serde_json::from_value(value).unwrap();
    assert!(read.previous_review.is_none());
}

#[test]
fn a_plan_round_trips_through_a_file() {
    let dir = env::temp_dir().join(format!("hulahoop-spec-{}", Uuid::now_v7()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("input.json");
    let mut original = spec("body");
    original.plan = Some(plan("# Plan\n\nUse Argon2id.".into()));
    original.write(&path).unwrap();
    let read = RunSpec::read(&path).unwrap();
    assert_eq!(read, original);
    assert_eq!(read.plan.unwrap().author, "Architect");
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn an_input_without_a_plan_still_reads() {
    let dir = env::temp_dir().join(format!("hulahoop-spec-{}", Uuid::now_v7()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("input.json");
    spec("body").write(&path).unwrap();
    let mut raw: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    raw.as_object_mut().unwrap().remove("plan");
    fs::write(&path, raw.to_string()).unwrap();
    assert_eq!(RunSpec::read(&path).unwrap().plan, None);
    fs::remove_dir_all(&dir).ok();
}

/// The plan is the contract for later turns: it is never cut, however long.
#[test]
fn a_long_plan_is_left_uncut() {
    let mut long = spec("body");
    let content = "p".repeat(20_000);
    long.plan = Some(plan(content.clone()));
    let trimmed = long.truncate_text();
    assert_eq!(trimmed.plan.unwrap().content, content);

    let mut huge = spec("body");
    let content = "q".repeat(MAX_TEXT_BYTES * 3);
    huge.plan = Some(plan(content.clone()));
    assert_eq!(huge.truncate_text().plan.unwrap().content, content);
}

fn feedback() -> PullRequestInput {
    PullRequestInput {
        number: 7,
        url: "https://github.com/acme/widgets/pull/7".into(),
        head_sha: "abc123".into(),
        checks: vec![FailingCheck {
            name: "ci".into(),
            conclusion: "failure".into(),
            url: Some("https://github.com/acme/widgets/runs/1".into()),
            title: Some("1 test failed".into()),
            summary: Some("s".repeat(MAX_COMMENT_BYTES * 3)),
            annotations: vec![CheckAnnotation {
                path: "src/lib.rs".into(),
                start_line: 4,
                level: "failure".into(),
                title: Some("rust/unused".into()),
                message: "m".repeat(MAX_COMMENT_BYTES * 3),
            }],
        }],
        comments: vec![ReviewCommentInput {
            path: "src/lib.rs".into(),
            line: 4,
            author: "github-advanced-security[bot]".into(),
            body: "b".repeat(MAX_COMMENT_BYTES * 3),
            url: None,
        }],
        omitted_checks: 0,
        omitted_comments: 0,
    }
}

#[test]
fn pull_request_feedback_round_trips_and_is_cut_to_the_comment_limit() {
    let dir = env::temp_dir().join(format!("hulahoop-spec-{}", Uuid::now_v7()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("input.json");
    let mut original = spec("body");
    original.pull_request = Some(feedback());
    original.write(&path).unwrap();
    assert_eq!(RunSpec::read(&path).unwrap(), original);

    let trimmed = original.truncate_text().pull_request.unwrap();
    let check = &trimmed.checks[0];
    assert!(check.summary.as_ref().unwrap().len() <= MAX_COMMENT_BYTES + 64);
    assert!(check.summary.as_ref().unwrap().contains("truncated at"));
    assert!(check.annotations[0].message.len() <= MAX_COMMENT_BYTES + 64);
    assert!(trimmed.comments[0].body.len() <= MAX_COMMENT_BYTES + 64);
    assert!(trimmed.comments[0].body.contains("truncated at"));
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn too_many_checks_annotations_and_comments_are_capped_and_counted() {
    let mut big = feedback();
    let check = big.checks[0].clone();
    big.checks = vec![check; MAX_PR_CHECKS + 5];
    for check in &mut big.checks {
        check.annotations = vec![check.annotations[0].clone(); MAX_PR_ANNOTATIONS + 5];
    }
    let comment = big.comments[0].clone();
    big.comments = vec![comment; MAX_PR_COMMENTS + 3];
    let mut original = spec("body");
    original.pull_request = Some(big);
    let trimmed = original.truncate_text().pull_request.unwrap();
    assert_eq!(trimmed.checks.len(), MAX_PR_CHECKS);
    assert_eq!(trimmed.omitted_checks, 5);
    assert!(trimmed
        .checks
        .iter()
        .all(|c| c.annotations.len() == MAX_PR_ANNOTATIONS));
    assert_eq!(trimmed.comments.len(), MAX_PR_COMMENTS);
    assert_eq!(trimmed.omitted_comments, 3);
}

#[test]
fn no_pull_request_is_no_section_and_an_old_input_still_reads() {
    let mut value = serde_json::to_value(spec("body")).unwrap();
    assert!(value
        .get("pull_request")
        .is_none_or(serde_json::Value::is_null));
    value.as_object_mut().unwrap().remove("pull_request");
    let read: RunSpec = serde_json::from_value(value).unwrap();
    assert!(read.pull_request.is_none());
}

fn project_repos() -> Vec<ProjectRepoInput> {
    vec![
        ProjectRepoInput {
            name: "api".into(),
            description: "The billing API.".into(),
            path: "/data/reference/01".into(),
            base_bookmark: "main".into(),
            own: true,
            full_name: None,
            empty: false,
        },
        ProjectRepoInput {
            name: "web".into(),
            description: "".into(),
            path: "/data/reference/02".into(),
            base_bookmark: "trunk".into(),
            own: false,
            full_name: Some("acme/web".into()),
            empty: true,
        },
    ]
}

#[test]
fn project_repos_round_trip_through_a_file() {
    let dir = env::temp_dir().join(format!("hulahoop-spec-{}", Uuid::now_v7()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("input.json");
    let mut original = spec("body");
    original.project_repos = project_repos();
    original.write(&path).unwrap();
    let raw: serde_json::Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    let listed = raw["project_repos"].as_array().unwrap();
    assert_eq!(listed.len(), 2);
    for key in ["name", "description", "path", "base_bookmark", "own"] {
        assert!(
            listed[0].get(key).is_some(),
            "project_repos entry has no {key}"
        );
    }
    assert_eq!(listed[0]["description"], "The billing API.");
    assert_eq!(listed[0]["own"], true);
    assert_eq!(listed[1]["own"], false);
    assert_eq!(RunSpec::read(&path).unwrap(), original);
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn an_input_without_project_repos_still_reads() {
    let mut value = serde_json::to_value(spec("body")).unwrap();
    value.as_object_mut().unwrap().remove("project_repos");
    let read: RunSpec = serde_json::from_value(value).unwrap();
    assert!(read.project_repos.is_empty());
}

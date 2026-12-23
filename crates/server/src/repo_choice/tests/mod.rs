use super::{one_line_reason, repository_lines};
use crate::model::Repo;
use chrono::Utc;
use uuid::Uuid;

fn repo(name: &str, description: Option<&str>) -> Repo {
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
        description: description.map(Into::into),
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

#[test]
fn each_repository_is_a_line_and_a_blank_description_says_so() {
    let lines = repository_lines(&[repo("api", Some("The API.")), repo("web", Some("  "))]);
    assert_eq!(lines, "- `api`: The API.\n- `web`: no description yet");
}

#[test]
fn a_reason_keeps_its_first_line_and_an_empty_one_is_none() {
    assert_eq!(
        one_line_reason("  It is there.\nMore.").as_deref(),
        Some("It is there.")
    );
    assert_eq!(one_line_reason(" \n "), None);
    assert_eq!(one_line_reason(&"x".repeat(400)).unwrap().len(), 300);
}

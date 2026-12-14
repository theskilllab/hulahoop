//! How `hulahoop update` reads the server's answer, without a server.

use crate::update::server::{read, Active};

const BODY: &str = r#"{
    "version": "0.4.0",
    "held": false,
    "active": [
        {"kind": "run", "task": "HUL-12", "title": "Fix the login", "agent": "Developer"},
        {"kind": "job", "job": "fetch", "task": "HUL-7"},
        {"kind": "job", "job": "fetch", "task": null}
    ]
}"#;

#[test]
fn a_status_with_a_run_and_jobs_parses() {
    let status = read(200, BODY).expect("the body parses");

    assert_eq!(status.version.as_deref(), Some("0.4.0"));
    assert!(!status.held);
    assert_eq!(status.active.len(), 3);
    let Active::Run { task, title, agent } = &status.active[0] else {
        panic!("the first entry is a run");
    };
    assert_eq!(
        (task.as_str(), title.as_str(), agent.as_str()),
        ("HUL-12", "Fix the login", "Developer")
    );
    let Active::Job { job, task } = &status.active[1] else {
        panic!("the second entry is a job");
    };
    assert_eq!((job.as_str(), task.as_deref()), ("fetch", Some("HUL-7")));
    let Active::Job { task, .. } = &status.active[2] else {
        panic!("the third entry is a job");
    };
    assert_eq!(task.as_deref(), None);
}

#[test]
fn a_development_server_says_no_version() {
    let status =
        read(200, r#"{"version": null, "held": true, "active": []}"#).expect("the body parses");

    assert_eq!(status.version, None);
    assert!(status.held);
    assert!(status.active.is_empty());
}

#[test]
fn a_404_is_a_server_older_than_this_command() {
    let error = read(404, "").expect_err("404 is an error");

    assert!(
        format!("{error:#}").contains(
            "the running server is older than this command; restart it (sudo systemctl restart hulahoop.service) or use the install script"
        ),
        "{error:#}"
    );
}

#[test]
fn another_status_names_the_code_and_the_body() {
    let error = read(500, "  database is locked\n").expect_err("500 is an error");

    let text = format!("{error:#}");
    assert!(text.contains("500"), "{text}");
    assert!(text.contains("database is locked"), "{text}");
}

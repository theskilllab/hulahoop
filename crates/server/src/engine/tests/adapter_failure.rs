use super::*;

fn completion(transcript: &str) -> RunCompletion {
    RunCompletion {
        status: "succeeded".into(),
        exit_code: Some(0),
        error: None,
        stop_kind: None,
        diff: String::new(),
        changed_paths: Vec::new(),
        commit: None,
        question: None,
        verdict: None,
        body: String::new(),
        reminded: false,
        tried_again: false,
        session_expired: false,
        plan: None,
        artifact_limit_hit: false,
        transcript: Some(transcript.to_string()),
        commit_name: None,
        commit_email: None,
        peak_memory_bytes: None,
        resource_scope: None,
        peak_process_bytes: None,
        cores_allowed: None,
        sandbox: None,
        cpu_cores: None,
        disk_growth_bytes: None,
        environment_files: Vec::new(),
        additions: None,
        deletions: None,
    }
}

#[test]
fn the_provider_refusal_is_quoted_instead_of_exiting_quietly() {
    let payload = completion(
        r#"{"type":"auto_retry_end","success":false,"attempt":3,"finalError":"400: {\"type\":\"server_error\",\"message\":\"Model deepseek-4.1-flash isn't included in OpenCode Go.\"}"}"#,
    );
    let said = adapter_failure(&payload).expect("a reason");
    assert!(said.contains("isn't included in OpenCode Go"), "got {said}");
}

#[test]
fn a_quiet_transcript_has_no_reason_to_quote() {
    assert!(adapter_failure(&completion(r#"{"type":"agent_settled","aborted":false}"#)).is_none());
}

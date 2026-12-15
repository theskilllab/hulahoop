//! What the writer's token may call, and the person tool that asks for the
//! notes: the plan's tests 8 and 11.

use super::*;

#[tokio::test]
async fn the_writer_lists_and_calls_only_the_five_read_tools_up_to_its_cap() {
    let f = fixture(true).await;
    f.write(&[], false).await.unwrap();
    let job = f.claim().await;
    let five: BTreeSet<String> = WRITER_TOOLS.iter().map(|t| t.to_string()).collect();
    assert_eq!(f.listed(&job.token).await, five);

    let changes = [
        ("comment", json!({"task": "EX-1", "body": "Hello."})),
        (
            "update_release",
            json!({"release": Uuid::now_v7().to_string(), "notes": "Mine."}),
        ),
        ("list_tasks", json!({})),
    ];
    for (tool, arguments) in changes {
        let (refused, why) = f.call(&job.token, tool, arguments).await;
        assert!(refused, "{tool} answered: {why}");
        assert!(why.contains(ONLY_READS), "{tool}: {why}");
    }
    assert_eq!(
        f.count("select count(*) from comments").await,
        0,
        "nothing the writer calls changes anything"
    );

    // Three refused calls so far; each counts toward the cap of 13.
    for call in 4..=13 {
        let (refused, why) = f
            .call(&job.token, "read_task", json!({"task": "EX-1"}))
            .await;
        assert!(!refused, "call {call} of 13 was refused: {why}");
    }
    let (refused, why) = f
        .call(&job.token, "read_task", json!({"task": "EX-2"}))
        .await;
    assert!(refused, "the call past max_calls answered: {why}");
    assert!(why.contains(READ_ENOUGH), "{why}");
}

#[tokio::test]
async fn a_conversations_lumi_token_still_lists_and_calls_every_person_tool() {
    let f = fixture(true).await;
    f.queue_lumi(json!({})).await;
    let job = f.claim().await;
    let listed = f.listed(&job.token).await;
    for tool in [
        "comment",
        "list_tasks",
        "update_release",
        "write_release_notes",
    ] {
        assert!(listed.contains(tool), "{tool} is not listed: {listed:?}");
    }
    let (refused, why) = f.call(&job.token, "list_tasks", json!({})).await;
    assert!(!refused, "{why}");
}

#[tokio::test]
async fn the_person_tool_asks_for_the_notes_as_the_app_does() {
    let f = fixture(true).await;
    let person = auth::create_api_token(&f.engine.db, f.owner, "mcp")
        .await
        .unwrap()
        .1;
    let arguments = json!({
        "repository": f.repo.to_string(),
        "commit": commit(8),
        "left_out": [{"task": "EX-3"}],
    });
    let (refused, answer) = f.call(&person, "write_release_notes", arguments).await;
    assert!(!refused, "{answer}");
    assert_eq!(f.lumi_jobs().await, 1);
    let job = f.claim().await;
    assert!(!job.payload["message"].as_str().unwrap().contains("EX-3"));

    let read = f
        .call(
            &person,
            "preview_release",
            json!({"repository": f.repo.to_string(), "commit": commit(8)}),
        )
        .await;
    let read: Value = serde_json::from_str(&read.1).unwrap();
    let state = read["notes_state"].as_str().unwrap_or_default();
    assert!(
        state.eq_ignore_ascii_case("none"),
        "nothing written for all three yet: {read}"
    );
    assert_eq!(read["notes_written"], false);
}

#[tokio::test]
async fn a_routine_cannot_ask_for_notes() {
    let f = fixture(true).await;
    f.queue_lumi(json!({"routine": {"firing_id": Uuid::now_v7().to_string()}}))
        .await;
    let job = f.claim().await;
    let arguments = json!({"repository": f.repo.to_string(), "commit": commit(8)});
    let (refused, why) = f.call(&job.token, "write_release_notes", arguments).await;
    assert!(refused, "{why}");
    assert!(!why.contains("there is no tool named"), "{why}");
    assert_eq!(f.lumi_jobs().await, 1, "only the routine's own job");
    assert_eq!(f.writings().await, 0);
}

#[tokio::test]
async fn a_person_who_is_no_member_gets_no_such_repository() {
    let f = fixture(true).await;
    let stranger = Uuid::now_v7();
    sqlx::query(
        "insert into users (id, name, email, created_at) values (?, 'Bo', 'bo@example.test', ?)",
    )
    .bind(stranger)
    .bind(now_rfc3339())
    .execute(&f.engine.db.pool)
    .await
    .unwrap();
    // A member of a workspace of their own, so the token itself is good.
    let elsewhere = Uuid::now_v7();
    sqlx::query("insert into workspaces (id, name, slug, default_prefix, created_at) values (?, 'Elsewhere', 'elsewhere', 'ELS', ?)")
        .bind(elsewhere).bind(now_rfc3339())
        .execute(&f.engine.db.pool).await.unwrap();
    sqlx::query(
        "insert into workspace_members (workspace_id, user_id, role) values (?, ?, 'owner')",
    )
    .bind(elsewhere)
    .bind(stranger)
    .execute(&f.engine.db.pool)
    .await
    .unwrap();
    let token = auth::create_api_token(&f.engine.db, stranger, "mcp")
        .await
        .unwrap()
        .1;
    let arguments = json!({"repository": f.repo.to_string(), "commit": commit(8)});
    let (refused, why) = f.call(&token, "write_release_notes", arguments).await;
    assert!(refused, "{why}");
    assert!(why.contains("no such repository"), "{why}");
    assert_eq!(f.lumi_jobs().await, 0);
}

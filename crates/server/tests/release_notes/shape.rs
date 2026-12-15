//! What the writer is given, where its answer shows, and what it never
//! changes: the plan's tests 1 to 7.

use super::*;

#[tokio::test]
async fn asking_queues_one_writer_job_with_the_skill_and_the_ticked_tasks_only() {
    let f = fixture(true).await;
    let asked = f.write(&[], false).await.unwrap();
    assert_eq!(asked["state"], "WRITING", "{asked}");
    assert_eq!(asked["written"], false);
    assert_eq!(asked["taskCount"], 3);
    assert_eq!(f.lumi_jobs().await, 1);

    let job = f.claim().await;
    let prompt = job.payload["system_prompt"].as_str().unwrap();
    assert!(
        prompt.starts_with("You write the notes for one release of a software project."),
        "{prompt}"
    );
    assert!(
        prompt.contains("## Highlights"),
        "the skill is in the prompt"
    );
    assert!(prompt.contains("Internal work"), "the internal-work rule");
    let message = job.payload["message"].as_str().unwrap();
    for line in [
        "- EX-1: Search the board",
        "- EX-2: Sign in again",
        "- EX-3: Move CI to new runners",
        "You may make at most 13 tool calls.",
    ] {
        assert!(message.contains(line), "{line:?} missing from {message}");
    }
    assert!(
        !message.contains("Description of task"),
        "no description is packed into the message: {message}"
    );
    let notes = &job.payload["release_notes"];
    assert_eq!(notes["max_calls"], 13, "min(60, 10 + 3 ticked tasks)");
    let given: BTreeSet<String> = notes["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_str().unwrap().to_string())
        .collect();
    let ticked: BTreeSet<String> = f.tasks.iter().map(Uuid::to_string).collect();
    assert_eq!(given, ticked);
    assert_eq!(job.payload["history"], json!([]));

    f.answer(job.id, ANSWER).await;
    let preview = f.preview(&[]).await;
    assert_eq!(preview["notes"], ANSWER);
    assert_eq!(preview["notesWriting"]["state"], "READY");
    assert_eq!(preview["notesWriting"]["written"], true);
    assert_eq!(preview["notesWriting"]["taskCount"], 3);
    assert_eq!(
        f.count("select count(*) from lumi_messages").await,
        0,
        "the answer is no Lumi message"
    );

    let again = f.write(&[], false).await.unwrap();
    assert_eq!(again["state"], "READY", "asking is idempotent");
    assert_eq!(f.lumi_jobs().await, 1, "a set written before costs nothing");
}

#[tokio::test]
async fn an_unsaved_release_and_the_draft_saved_from_it_show_the_same_written_text() {
    let f = fixture(true).await;
    let before = f.preview(&[]).await;
    assert_eq!(before["notes"], PLAIN, "the plain lines until written");
    assert_eq!(before["notesWriting"]["state"], "NONE");

    f.written(&[], ANSWER).await;
    let preview = f.preview(&[]).await;
    assert_eq!(preview["notes"], ANSWER);
    assert_eq!(preview["notesWriting"]["state"], "READY");

    let draft = f.draft("v0.2.0", None, &[]).await;
    let read = f.release(draft).await;
    assert_eq!(read["notes"], ANSWER);
    assert_eq!(read["notesEdited"], false);
    assert_eq!(read["notesWriting"]["state"], "READY");
    assert_eq!(read["notesWriting"]["written"], true);
    assert_eq!(
        f.stored_notes(draft).await,
        None,
        "nothing is copied into releases.notes"
    );
}

#[tokio::test]
async fn numbers_and_links_are_removed_from_the_answer() {
    let f = fixture(true).await;
    let answer = "```markdown\nSearch is here (EX-1).\n\n## Fixed\n\n- **Sign-in failed** [EX-2] after an update, see #41 or https://github.com/acme/app/pull/41.\n- **Colours** such as #a0b1c2 stay.\n```";
    f.written(&[], answer).await;
    let notes = f.preview(&[]).await["notes"].as_str().unwrap().to_string();
    for gone in ["EX-1", "EX-2", "#41", "github.com", "```", "  ", " ."] {
        assert!(!notes.contains(gone), "{gone:?} is still in {notes:?}");
    }
    for kept in [
        "Search is here.",
        "**Sign-in failed**",
        "#a0b1c2",
        "## Fixed",
    ] {
        assert!(notes.contains(kept), "{kept:?} is missing from {notes:?}");
    }
}

#[tokio::test]
async fn an_unticked_task_is_never_given_to_the_writer_nor_mentioned() {
    let f = fixture(true).await;
    let ci = f.tasks[2];
    f.written(&[], ANSWER).await;

    let unticked = f.preview(&[ci]).await;
    assert_eq!(
        unticked["notes"], PLAIN_WITHOUT_CI,
        "the written text of A, B, C does not stand for A, B"
    );
    assert_eq!(unticked["notesWriting"]["written"], false);

    let asked = f.write(&[ci], false).await.unwrap();
    assert_eq!(asked["state"], "WRITING");
    assert_eq!(asked["taskCount"], 2);
    let job = f.claim().await;
    let message = job.payload["message"].as_str().unwrap();
    assert!(!message.contains("EX-3"), "{message}");
    assert!(!message.contains("Move CI"), "{message}");
    let (refused, why) = f
        .call(&job.token, "read_task", json!({"task": "EX-3"}))
        .await;
    assert!(refused, "{why}");
    assert!(why.contains(NOT_IN_THE_NOTES), "{why}");
    let (refused, why) = f
        .call(&job.token, "read_comments", json!({"task": "EX-3"}))
        .await;
    assert!(refused && why.contains(NOT_IN_THE_NOTES), "{why}");
    let (refused, why) = f
        .call(&job.token, "read_task", json!({"task": "EX-1"}))
        .await;
    assert!(!refused, "{why}");

    let jobs = f.lumi_jobs().await;
    let ticked_back = f.preview(&[]).await;
    assert_eq!(
        ticked_back["notes"], ANSWER,
        "the earlier text is found again"
    );
    let asked = f.write(&[], false).await.unwrap();
    assert_eq!(asked["state"], "READY");
    assert_eq!(f.lumi_jobs().await, jobs, "at no cost");
}

#[tokio::test]
async fn notes_a_person_edited_are_never_replaced() {
    let f = fixture(true).await;
    let mine = "My own words about this release.";
    let edited = f.draft("v0.2.0", Some(mine), &[]).await;
    f.written(&[], ANSWER).await;

    let read = f.release(edited).await;
    assert_eq!(read["notes"], mine);
    assert_eq!(read["notesEdited"], true);
    assert_eq!(
        read["notesWriting"]["state"], "READY",
        "the writing is reported, so the sheet can offer to replace the edits"
    );
    assert_eq!(read["notesWriting"]["written"], false, "{read}");
    assert_eq!(f.stored_notes(edited).await.as_deref(), Some(mine));

    // A sheet that sends back the written text it was shown does not freeze it.
    let untouched = f.draft("v0.3.0", None, &[]).await;
    let query = r#"mutation($id: ID!, $input: ReleaseChange!) { updateRelease(id: $id, input: $input) { notes notesEdited } }"#;
    let saved = f
        .gql(
            query,
            json!({ "id": untouched, "input": { "notes": ANSWER } }),
        )
        .await
        .unwrap_or_else(|error| panic!("updateRelease was refused: {error}"));
    assert_eq!(saved["updateRelease"]["notesEdited"], false);
    assert_eq!(saved["updateRelease"]["notes"], ANSWER);
    assert_eq!(f.stored_notes(untouched).await, None);
}

#[tokio::test]
async fn replacing_edited_notes_clears_them_and_shows_the_written_text() {
    let f = fixture(true).await;
    let edited = f
        .draft("v0.2.0", Some("My own words about this release."), &[])
        .await;
    f.written(&[], ANSWER).await;

    // The sheet's Replace saves blank notes, giving them back to the server.
    let query = r#"mutation($id: ID!, $input: ReleaseChange!) { updateRelease(id: $id, input: $input) { notes notesEdited notesWriting { state written } } }"#;
    let saved = f
        .gql(query, json!({ "id": edited, "input": { "notes": "" } }))
        .await
        .unwrap_or_else(|error| panic!("updateRelease was refused: {error}"));
    let replaced = &saved["updateRelease"];
    assert_eq!(replaced["notesEdited"], false, "{replaced}");
    assert_eq!(replaced["notes"], ANSWER);
    assert_eq!(replaced["notesWriting"]["written"], true);
    assert_eq!(f.stored_notes(edited).await, None);
}

#[tokio::test]
async fn with_no_writer_connected_the_plain_lines_stay_and_nothing_is_queued() {
    let f = fixture(false).await;
    let asked = f.write(&[], false).await.unwrap();
    assert_eq!(asked["state"], "NONE", "{asked}");
    assert_eq!(asked["written"], false);
    assert_eq!(asked["reason"], Value::Null, "nothing is said about it");
    assert_eq!(f.writings().await, 0);
    assert_eq!(f.lumi_jobs().await, 0);

    let preview = f.preview(&[]).await;
    assert_eq!(preview["notes"], PLAIN);
    assert_eq!(preview["notesWriting"]["state"], "NONE");
    // What publishing reads (ReleaseRead.notes): the plain lines.
    let draft = f.draft("v0.2.0", None, &[]).await;
    let read = f.release(draft).await;
    assert_eq!(read["notes"], PLAIN);
    assert_eq!(read["notesWriting"]["state"], "NONE");
}

#[tokio::test]
async fn with_no_ticked_task_the_notes_say_nothing_is_new_and_no_writer_is_asked() {
    let f = fixture(true).await;
    let asked = f.write(&f.tasks, false).await.unwrap();
    assert_eq!(asked["state"], "NONE", "{asked}");
    assert_eq!(asked["taskCount"], 0);
    assert_eq!(f.lumi_jobs().await, 0);
    assert_eq!(f.writings().await, 0);

    let preview = f.preview(&f.tasks).await;
    assert_eq!(preview["notes"], NOTHING_NEW);
    assert_eq!(preview["notesWriting"]["written"], false);
    let draft = f.draft("v0.2.0", None, &f.tasks).await;
    assert_eq!(f.release(draft).await["notes"], NOTHING_NEW);
}

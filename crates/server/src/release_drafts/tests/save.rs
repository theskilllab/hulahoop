//! Saving, reading, editing and deleting a draft, and every refusal of a
//! save, through the GraphQL fields the app uses.

use super::{commit, keys, world};
use crate::db::now_rfc3339;
use serde_json::{json, Value};
use uuid::Uuid;

#[tokio::test]
async fn a_draft_is_saved_read_edited_and_deleted_and_github_saw_only_reads() {
    let w = world().await;
    let created = w
        .create(w.new_release("v0.2.0", json!({ "name": "Spring" })))
        .await
        .unwrap();
    let id = created["id"].clone();
    let read = w.read(&id).await;
    assert_eq!(read, created);
    assert_eq!(read["milestoneId"], json!(w.milestone));
    assert_eq!(read["repo"]["id"], json!(w.app));
    assert_eq!(read["repo"]["name"], "app");
    assert_eq!(read["version"], "v0.2.0");
    assert_eq!(read["name"], "Spring");
    assert_eq!(read["target"], "main");
    assert_eq!(read["targetCommit"], commit(8));
    assert_eq!(read["notes"], "- Add search (#11)\n- Fix login");
    assert_eq!(read["notesEdited"], false);
    assert_eq!(read["prerelease"], false);
    assert_eq!(read["status"], "DRAFT");
    assert_eq!(keys(&read), ["BAL-2", "BAL-3"]);
    assert_eq!(read["tasks"][0]["prNumber"], 11);
    assert_eq!(read["tasks"][1]["prNumber"], Value::Null);
    assert_eq!(read["tasks"][0]["leftOut"], false);
    assert_eq!(read["tasksProblem"], Value::Null);
    assert_eq!(read["publishError"], Value::Null);
    assert_eq!(read["publishUnanswered"], false);
    assert_eq!(read["publishedAt"], Value::Null);
    assert_eq!(read["githubUrl"], Value::Null);
    assert!(read["createdAt"].is_string() && read["updatedAt"].is_string());
    assert_eq!(w.list().await, json!([created]));

    let edited = w
        .update(&id, json!({ "version": "v0.2.1", "name": "" }))
        .await
        .unwrap();
    assert_eq!(edited["version"], "v0.2.1");
    assert_eq!(edited["name"], Value::Null, "a blank name is cleared");
    assert_eq!(edited["target"], "main");
    assert_eq!(w.read(&id).await, edited);

    assert_eq!(w.delete(&id).await.unwrap(), true);
    assert_eq!(w.read(&id).await, Value::Null);
    assert_eq!(w.list().await, json!([]));

    let fake = w.fake.lock().unwrap();
    let reads = fake
        .seen
        .iter()
        .filter(|(_, path)| path.contains("/commits/"))
        .count();
    assert!(reads > 0, "the target was asked of GitHub");
    let written: Vec<_> = fake
        .seen
        .iter()
        .filter(|(method, _)| method != "GET")
        .collect();
    assert!(written.is_empty(), "GitHub was sent {written:?}");
}

#[tokio::test]
async fn releases_of_a_milestone_are_listed_newest_first() {
    let w = world().await;
    let first = w.create(w.new_release("v0.2.0", json!({}))).await.unwrap();
    let second = w.create(w.new_release("v0.3.0", json!({}))).await.unwrap();
    let listed = w.list().await;
    let versions: Vec<&str> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["version"].as_str().unwrap())
        .collect();
    assert_eq!(versions, ["v0.3.0", "v0.2.0"]);
    assert_eq!(listed[0]["id"], second["id"]);
    assert_eq!(listed[1]["id"], first["id"]);
}

#[tokio::test]
async fn a_target_of_main_keeps_the_commit_it_meant_until_a_save_gives_a_target() {
    let w = world().await;
    let created = w.create(w.new_release("v0.2.0", json!({}))).await.unwrap();
    let id = created["id"].clone();
    assert_eq!(created["target"], "main");
    assert_eq!(created["targetCommit"], commit(8));

    w.move_main(commit(7));
    let asked = w.commit_reads();
    let renamed = w.update(&id, json!({ "name": "Spring" })).await.unwrap();
    assert_eq!(
        renamed["targetCommit"],
        commit(8),
        "a save without a target keeps the commit"
    );
    assert_eq!(w.read(&id).await["targetCommit"], commit(8));
    assert_eq!(
        w.commit_reads(),
        asked,
        "a save without a target asks GitHub nothing"
    );

    let moved = w.update(&id, json!({ "target": "main" })).await.unwrap();
    assert_eq!(moved["target"], "main");
    assert_eq!(
        moved["targetCommit"],
        commit(7),
        "the same target text is resolved again"
    );
    assert_eq!(keys(&moved), ["BAL-2", "BAL-3"]);

    let pinned = w.update(&id, json!({ "target": commit(4) })).await.unwrap();
    assert_eq!(pinned["target"], commit(4));
    assert_eq!(pinned["targetCommit"], commit(4));
    assert_eq!(keys(&pinned), ["BAL-2"]);
}

#[tokio::test]
async fn an_unknown_target_or_an_unreachable_github_stores_nothing() {
    let w = world().await;
    let refused = w
        .create(w.new_release("v0.2.0", json!({ "target": "nope" })))
        .await
        .unwrap_err();
    assert_eq!(
        refused,
        "GitHub knows no branch or commit `nope` in acme/app"
    );
    w.fake.lock().unwrap().unprocessable.push("bad-ref".into());
    let refused = w
        .create(w.new_release("v0.2.0", json!({ "target": "bad-ref" })))
        .await
        .unwrap_err();
    assert_eq!(
        refused,
        "GitHub knows no branch or commit `bad-ref` in acme/app"
    );
    let refused = w
        .create(w.new_release("v0.2.0", json!({ "target": "  " })))
        .await
        .unwrap_err();
    assert_eq!(refused, "a release needs a target: a branch or a commit");

    w.fake.lock().unwrap().down = true;
    let refused = w.create(w.new_release("v0.2.0", json!({}))).await;
    assert!(
        refused.is_err(),
        "a draft is never stored without its commit"
    );
    assert_eq!(w.list().await, json!([]));

    w.fake.lock().unwrap().down = false;
    let draft = w.create(w.new_release("v0.2.0", json!({}))).await.unwrap();
    w.fake.lock().unwrap().down = true;
    assert!(w
        .update(&draft["id"], json!({ "target": "main" }))
        .await
        .is_err());
    w.fake.lock().unwrap().down = false;
    let refused = w
        .update(&draft["id"], json!({ "target": "nope" }))
        .await
        .unwrap_err();
    assert_eq!(
        refused,
        "GitHub knows no branch or commit `nope` in acme/app"
    );
    assert_eq!(w.read(&draft["id"]).await["targetCommit"], commit(8));
}

#[tokio::test]
async fn a_version_that_is_a_tag_or_already_a_release_of_the_repository_is_refused() {
    let w = world().await;
    let refused = w
        .create(w.new_release("v0.1.0", json!({})))
        .await
        .unwrap_err();
    assert_eq!(refused, "`v0.1.0` is already a tag on acme/app");
    let refused = w
        .create(w.new_release("nightly", json!({})))
        .await
        .unwrap_err();
    assert_eq!(
        refused, "`nightly` is already a tag on acme/app",
        "any tag counts, not only releases"
    );

    let first = w.create(w.new_release("v0.2.0", json!({}))).await.unwrap();
    let refused = w
        .create(w.new_release(" v0.2.0 ", json!({})))
        .await
        .unwrap_err();
    assert_eq!(refused, "acme/app already has a release v0.2.0");
    let other = w.create(w.new_release("v0.3.0", json!({}))).await.unwrap();
    let refused = w
        .update(&other["id"], json!({ "version": "v0.2.0" }))
        .await
        .unwrap_err();
    assert_eq!(refused, "acme/app already has a release v0.2.0");
    let refused = w
        .update(&other["id"], json!({ "version": "v0.1.0" }))
        .await
        .unwrap_err();
    assert_eq!(refused, "`v0.1.0` is already a tag on acme/app");
    let kept = w
        .update(&first["id"], json!({ "version": "v0.2.0" }))
        .await
        .unwrap();
    assert_eq!(
        kept["version"], "v0.2.0",
        "a row does not clash with itself"
    );

    let elsewhere = w
        .create(w.new_release("v0.2.0", json!({ "repoId": w.web })))
        .await
        .unwrap();
    assert_eq!(elsewhere["repo"]["name"], "web");
    assert_eq!(w.list().await.as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn a_version_that_cannot_be_a_tag_name_is_refused() {
    let w = world().await;
    let long = "v".repeat(101);
    for bad in [
        "",
        "  ",
        "-v1",
        ".v1",
        "/v1",
        "v1..2",
        "v1/",
        "v1.",
        "v1.lock",
        "v 1",
        "v1~",
        "v1:2",
        "v1^",
        "v1?",
        "v1*",
        "v1[",
        "v1\\2",
        "v1@{2",
        long.as_str(),
    ] {
        let refused = w.create(w.new_release(bad, json!({}))).await.unwrap_err();
        assert_eq!(
            refused,
            format!("`{}` cannot be a tag name", bad.trim()),
            "{bad:?}"
        );
    }
    let longest = "v".repeat(100);
    for good in [
        "v0.2.0",
        "app-v1.2.0",
        "release/1.0+build",
        "v1_2",
        longest.as_str(),
    ] {
        let created = w
            .create(w.new_release(good, json!({})))
            .await
            .unwrap_or_else(|e| panic!("{good}: {e}"));
        assert_eq!(created["version"], good);
    }
}

#[tokio::test]
async fn pre_release_defaults_to_on_for_a_version_with_a_suffix() {
    let w = world().await;
    for (version, expected) in [
        ("v0.2.0-rc1", true),
        ("v0.2.0", false),
        ("app-v1.2.0", false),
        ("1.0-beta", true),
    ] {
        let created = w.create(w.new_release(version, json!({}))).await.unwrap();
        assert_eq!(created["prerelease"], expected, "{version}");
    }
    let given = w
        .create(w.new_release("v0.3.0-rc1", json!({ "prerelease": false })))
        .await
        .unwrap();
    assert_eq!(given["prerelease"], false, "a given value wins");
    let given = w
        .create(w.new_release("v0.4.0", json!({ "prerelease": true })))
        .await
        .unwrap();
    assert_eq!(given["prerelease"], true, "a given value wins");

    let stable = w.create(w.new_release("v0.5.0", json!({}))).await.unwrap();
    let renamed = w
        .update(&stable["id"], json!({ "version": "v0.5.0-rc1" }))
        .await
        .unwrap();
    assert_eq!(
        renamed["prerelease"], false,
        "an update keeps the stored value"
    );
    let changed = w
        .update(&stable["id"], json!({ "prerelease": true }))
        .await
        .unwrap();
    assert_eq!(changed["prerelease"], true);
}

#[tokio::test]
async fn a_milestone_of_another_project_or_a_repository_without_github_is_refused() {
    let w = world().await;
    let made_from = "a release is made from a milestone of the repository's project";
    for milestone in [w.foreign_milestone, w.loose_milestone, Uuid::now_v7()] {
        let refused = w
            .create(w.new_release("v0.2.0", json!({ "milestoneId": milestone })))
            .await
            .unwrap_err();
        assert_eq!(refused, made_from, "{milestone}");
    }
    let refused = w
        .create(w.new_release("v0.2.0", json!({ "repoId": w.local })))
        .await
        .unwrap_err();
    assert_eq!(
        refused,
        "local has no GitHub remote, so a release cannot be published from it"
    );
    let stranger = Uuid::now_v7().to_string();
    let refused = w
        .create(w.new_release("v0.2.0", json!({ "leftOut": [stranger] })))
        .await
        .unwrap_err();
    assert_eq!(
        refused,
        format!("{stranger} is not a task of this workspace")
    );
    assert_eq!(w.list().await, json!([]));
}

#[tokio::test]
async fn a_commit_the_stored_line_does_not_hold_has_no_tasks_yet_and_queues_one_fetch() {
    let w = world().await;
    let held = w.create(w.new_release("v0.2.0", json!({}))).await.unwrap();
    assert_eq!(
        w.fetches(w.app).await,
        0,
        "a commit the line holds queues none"
    );

    w.move_main(commit(9));
    let ahead = w
        .update(&held["id"], json!({ "target": "main" }))
        .await
        .unwrap();
    assert_eq!(ahead["targetCommit"], commit(9));
    assert_eq!(ahead["tasks"], json!([]));
    assert_eq!(ahead["notes"], "");
    let short = &commit(9)[..7];
    assert_eq!(
        ahead["tasksProblem"],
        format!("`{short}` is not on `main` as Hulahoop last fetched it, so its tasks are not known yet")
    );
    assert_eq!(w.fetches(w.app).await, 1);
    w.read(&held["id"]).await;
    w.list().await;
    assert_eq!(w.fetches(w.app).await, 1, "a read never queues a fetch");
    w.update(&held["id"], json!({ "name": "Spring" }))
        .await
        .unwrap();
    assert_eq!(
        w.fetches(w.app).await,
        1,
        "a save without a target queues none"
    );

    let created = w.create(w.new_release("v0.3.0", json!({}))).await.unwrap();
    assert_eq!(created["tasks"], json!([]));
    assert_eq!(
        w.fetches(w.app).await,
        2,
        "a create that resolved a commit off the line queues one"
    );
}

#[tokio::test]
async fn edit_and_delete_are_refused_on_a_published_release_and_on_an_unanswered_publish() {
    let w = world().await;
    let draft = w.create(w.new_release("v0.2.0", json!({}))).await.unwrap();
    let id = draft["id"].clone();

    w.set_column(&id, "published_at", Some(&now_rfc3339()))
        .await;
    w.set_column(
        &id,
        "github_url",
        Some("https://github.com/acme/app/releases/tag/v0.2.0"),
    )
    .await;
    let read = w.read(&id).await;
    assert_eq!(read["status"], "PUBLISHED");
    assert_eq!(
        read["githubUrl"],
        "https://github.com/acme/app/releases/tag/v0.2.0"
    );
    assert!(read["publishedAt"].is_string());
    let published = "a published release cannot be changed";
    assert_eq!(
        w.update(&id, json!({ "name": "x" })).await.unwrap_err(),
        published
    );
    assert_eq!(w.delete(&id).await.unwrap_err(), published);

    w.set_column(&id, "published_at", None).await;
    w.set_column(&id, "publish_started_at", Some(&now_rfc3339()))
        .await;
    w.set_column(&id, "publish_error", Some("GitHub did not answer"))
        .await;
    let read = w.read(&id).await;
    assert_eq!(read["status"], "DRAFT");
    assert_eq!(read["publishUnanswered"], true);
    assert_eq!(read["publishError"], "GitHub did not answer");
    let unanswered =
        "the last publish got no answer from GitHub; publish again to find out whether it was made";
    assert_eq!(
        w.update(&id, json!({ "name": "x" })).await.unwrap_err(),
        unanswered
    );
    assert_eq!(w.delete(&id).await.unwrap_err(), unanswered);
    assert_eq!(w.read(&id).await["version"], "v0.2.0");

    let unknown = json!(Uuid::now_v7());
    assert_eq!(
        w.update(&unknown, json!({ "name": "x" }))
            .await
            .unwrap_err(),
        "no such release"
    );
    assert_eq!(w.delete(&unknown).await.unwrap_err(), "no such release");
    assert_eq!(w.read(&unknown).await, Value::Null);
}

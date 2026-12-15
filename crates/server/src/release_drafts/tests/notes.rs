//! Notes are derived from the task list until a person edits them: the
//! prefill leaves out the marked tasks and follows the marks, and a stored
//! text never changes by itself.

use super::{keys, world};
use serde_json::{json, Value};

fn left_out(release: &Value) -> Vec<(String, bool)> {
    release["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|task| {
            (
                task["issue"]["key"].as_str().unwrap().to_string(),
                task["leftOut"].as_bool().unwrap(),
            )
        })
        .collect()
}

#[tokio::test]
async fn the_prefill_leaves_out_the_marked_tasks_and_follows_the_marks() {
    let w = world().await;
    let search = w.task_id("BAL-2").await;
    let login = w.task_id("BAL-3").await;
    let created = w
        .create(w.new_release("v0.2.0", json!({ "leftOut": [search] })))
        .await
        .unwrap();
    let id = created["id"].clone();
    assert_eq!(created["notes"], "- Fix login");
    assert_eq!(created["notesEdited"], false);
    assert_eq!(
        left_out(&created),
        [("BAL-2".into(), true), ("BAL-3".into(), false)]
    );

    let marked = w.update(&id, json!({ "leftOut": [login] })).await.unwrap();
    assert_eq!(
        marked["notes"], "- Add search (#11)",
        "leftOut replaces the whole set"
    );
    assert_eq!(
        left_out(&marked),
        [("BAL-2".into(), false), ("BAL-3".into(), true)]
    );

    let renamed = w.update(&id, json!({ "name": "Spring" })).await.unwrap();
    assert_eq!(
        renamed["notes"], "- Add search (#11)",
        "a save without leftOut keeps the marks"
    );

    let cleared = w.update(&id, json!({ "leftOut": [] })).await.unwrap();
    assert_eq!(cleared["notes"], "- Add search (#11)\n- Fix login");
    assert_eq!(cleared["notesEdited"], false);

    let both = w
        .update(&id, json!({ "leftOut": [search, login] }))
        .await
        .unwrap();
    assert_eq!(
        both["notes"], "Nothing new in this release.",
        "every task left out: nothing new, not an empty text"
    );
}

#[tokio::test]
async fn a_new_task_on_the_line_joins_unedited_notes() {
    let w = world().await;
    let created = w
        .create(w.new_release("v0.2.0", json!({ "target": super::commit(7) })))
        .await
        .unwrap();
    w.task(4, "Dark mode", 7, Some(14)).await;
    let read = w.read(&created["id"]).await;
    assert_eq!(keys(&read), ["BAL-2", "BAL-3", "BAL-4"]);
    assert_eq!(
        read["notes"],
        "- Add search (#11)\n- Fix login\n- Dark mode (#14)"
    );
}

#[tokio::test]
async fn edited_notes_stop_changing_and_blank_text_brings_the_prefill_back() {
    let w = world().await;
    let login = w.task_id("BAL-3").await;
    let created = w
        .create(w.new_release("v0.2.0", json!({ "target": super::commit(7) })))
        .await
        .unwrap();
    let id = created["id"].clone();

    let written = "  Search is here.\n\nAnd login works again.\n";
    let edited = w.update(&id, json!({ "notes": written })).await.unwrap();
    assert_eq!(
        edited["notes"], written,
        "stored exactly as sent, untrimmed"
    );
    assert_eq!(edited["notesEdited"], true);

    let marked = w.update(&id, json!({ "leftOut": [login] })).await.unwrap();
    assert_eq!(
        marked["notes"], written,
        "a changed mark does not touch edited notes"
    );
    w.task(4, "Dark mode", 7, Some(14)).await;
    let read = w.read(&id).await;
    assert_eq!(keys(&read), ["BAL-2", "BAL-3", "BAL-4"]);
    assert_eq!(
        read["notes"], written,
        "a changed task list does not touch edited notes"
    );
    assert_eq!(read["notesEdited"], true);
    let kept = w.update(&id, json!({ "name": "Spring" })).await.unwrap();
    assert_eq!(
        kept["notes"], written,
        "a save without notes changes nothing"
    );

    let blank = w.update(&id, json!({ "notes": " \n " })).await.unwrap();
    assert_eq!(blank["notesEdited"], false);
    assert_eq!(blank["notes"], "- Add search (#11)\n- Dark mode (#14)");
}

#[tokio::test]
async fn text_equal_to_the_prefill_is_not_stored() {
    let w = world().await;
    let search = w.task_id("BAL-2").await;
    let created = w
        .create(w.new_release(
            "v0.2.0",
            json!({ "notes": "- Add search (#11)\n- Fix login" }),
        ))
        .await
        .unwrap();
    let id = created["id"].clone();
    assert_eq!(
        created["notesEdited"], false,
        "the sheet sent back what it was shown"
    );

    let same_save = w
        .update(&id, json!({ "leftOut": [search], "notes": "- Fix login" }))
        .await
        .unwrap();
    assert_eq!(
        same_save["notesEdited"], false,
        "compared with the prefill after this save's marks"
    );
    let followed = w.update(&id, json!({ "leftOut": [] })).await.unwrap();
    assert_eq!(
        followed["notes"], "- Add search (#11)\n- Fix login",
        "the notes still follow the marks"
    );

    let shown = w
        .create(w.new_release(
            "v0.3.0",
            json!({ "notes": "- Fix login", "leftOut": [search] }),
        ))
        .await
        .unwrap();
    assert_eq!(shown["notesEdited"], false);
    let differs = w
        .create(w.new_release("v0.4.0", json!({ "notes": "- Fix login" })))
        .await
        .unwrap();
    assert_eq!(differs["notesEdited"], true);
    assert_eq!(differs["notes"], "- Fix login");
}

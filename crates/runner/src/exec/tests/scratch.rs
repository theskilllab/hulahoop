use super::{is_repo_less, prepare_scratch, remove_scratch, write_skills};
use std::{env, fs};

/// A repo-less run works in its own empty directory under the data dir,
/// gets its skills written there like a checkout would, starts clean on a
/// retry, and leaves nothing behind once it is removed.
#[test]
fn a_repo_less_run_gets_a_private_scratch_directory() {
    let data = env::temp_dir().join(format!("hulahoop-scratch-{}", uuid::Uuid::now_v7()));
    let run_id = uuid::Uuid::now_v7().to_string();
    let spec = serde_json::json!({
        "checkout": "none",
        "repo_path": null,
        "clone_url": null,
        "skills": [{ "name": "Report", "description": "how", "body": "# Report" }],
    });
    assert!(is_repo_less(&spec));
    assert!(!is_repo_less(&serde_json::json!({ "checkout": "repo" })));
    assert!(!is_repo_less(&serde_json::json!({})));

    let dir = prepare_scratch(&data, &run_id).expect("scratch");
    assert_eq!(dir, data.join("scratch").join(&run_id));
    assert_eq!(dir.read_dir().unwrap().count(), 0, "starts empty");
    write_skills(&spec, &dir).expect("skills");
    assert!(dir.join(".hulahoop/skills/report/SKILL.md").exists());
    fs::write(dir.join("left-over.txt"), "x").unwrap();

    let again = prepare_scratch(&data, &run_id).expect("scratch again");
    assert_eq!(again.read_dir().unwrap().count(), 0, "a retry starts clean");

    remove_scratch(&data, &run_id);
    assert!(!again.exists());
    assert!(prepare_scratch(&data, "../escape").is_err());
    let _ = fs::remove_dir_all(&data);
}

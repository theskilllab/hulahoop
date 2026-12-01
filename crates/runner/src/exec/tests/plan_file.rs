//! `plan.md` in the artifact directory is the turn's plan; the runner hands
//! its text to the server in the completion.

use super::read_plan;

fn dir(tag: &str) -> std::path::PathBuf {
    let dir =
        std::env::temp_dir().join(format!("hulahoop-plan-file-{tag}-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn an_absent_plan_is_none() {
    let dir = dir("absent");
    assert_eq!(read_plan(&dir), None);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_empty_or_blank_plan_is_none() {
    let dir = dir("blank");
    std::fs::write(dir.join("plan.md"), "").unwrap();
    assert_eq!(read_plan(&dir), None);
    std::fs::write(dir.join("plan.md"), "  \n\t \n").unwrap();
    assert_eq!(read_plan(&dir), None);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_oversized_plan_is_none() {
    let dir = dir("big");
    std::fs::write(dir.join("plan.md"), "x".repeat(300 * 1024)).unwrap();
    assert_eq!(read_plan(&dir), None);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_plan_longer_than_a_summary_is_read_whole() {
    let dir = dir("whole");
    let plan = format!("# Plan\n\n{}", "Decision. ".repeat(3_000));
    std::fs::write(dir.join("plan.md"), &plan).unwrap();
    assert_eq!(read_plan(&dir), Some(plan));
    let _ = std::fs::remove_dir_all(dir);
}

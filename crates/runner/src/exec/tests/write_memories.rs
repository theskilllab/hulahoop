use super::write_memories;

#[test]
fn notes_are_written_and_a_forgotten_one_is_cleared() {
    let dir = std::env::temp_dir().join(format!("hulahoop-memory-{}", uuid::Uuid::now_v7()));
    let old = dir.join(".hulahoop/memory/9-old.md");
    std::fs::create_dir_all(old.parent().unwrap()).unwrap();
    std::fs::write(&old, "old").unwrap();
    let spec = serde_json::json!({ "memories": [
        { "file": "1-a.md", "body": "# A" },
        { "file": "../../escape.md", "body": "x" },
    ]});
    write_memories(&spec, &dir).unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.join(".hulahoop/memory/1-a.md")).unwrap(),
        "# A"
    );
    assert!(dir.join(".hulahoop/memory/escape.md").exists());
    assert!(!dir.join("escape.md").exists());
    assert!(!old.exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_spec_without_memories_writes_nothing() {
    let dir = std::env::temp_dir().join(format!("hulahoop-nomem-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir_all(&dir).unwrap();
    write_memories(&serde_json::json!({}), &dir).unwrap();
    assert!(!dir.join(".hulahoop/memory").exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

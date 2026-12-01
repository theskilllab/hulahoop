use super::write_skills;

/// The prompt names a skill by its path, so the file has to land exactly
/// there: a slug rule that differs between server and runner sends the agent
/// to a file that does not exist.
#[test]
fn a_skill_lands_where_the_prompt_says_it_does() {
    let dir = std::env::temp_dir().join(format!("hulahoop-skills-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir_all(&dir).expect("checkout");
    let spec = serde_json::json!({ "skills": [
        { "name": "House Style", "description": "how we write", "body": "# House Style\nUse sentences." },
        { "name": "", "description": "no name", "body": "ignored" },
    ]});
    write_skills(&spec, &dir).expect("write skills");
    let path = dir.join(".hulahoop/skills/house-style/SKILL.md");
    assert_eq!(
        std::fs::read_to_string(&path).expect("skill file"),
        "# House Style\nUse sentences."
    );
    assert!(dir.join(".hulahoop/skills").read_dir().unwrap().count() == 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_agent_with_no_skills_writes_nothing() {
    let dir = std::env::temp_dir().join(format!("hulahoop-no-skills-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir_all(&dir).expect("checkout");
    write_skills(&serde_json::json!({}), &dir).expect("no skills");
    assert!(!dir.join(".hulahoop").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

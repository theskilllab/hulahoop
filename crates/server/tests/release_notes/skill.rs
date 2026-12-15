//! The rules the writer reads at every run: a `release-notes` skill seeded
//! per workspace and edited on the Skills screen, with the shipped text as
//! the fallback. The plan's test 10 and the skill text test.

use super::*;

#[test]
fn the_shipped_rules_have_the_shape_and_name_no_project() {
    let text = shipped_skill();
    for named in ["Hulahoop", "HUL-", "Lumi"] {
        assert!(!text.contains(named), "the rules name {named:?}");
    }
    for rule in [
        "name: release-notes",
        "## Before you update",
        "## Highlights",
        "at most three",
        "## New",
        "## Fixed",
        "## Security",
        "## Good to know",
        "Internal work",
        "Task numbers, pull request numbers",
        "If no task says so,",
        "Nothing new for users in this release.",
    ] {
        assert!(text.contains(rule), "{rule:?} is missing from the rules");
    }
}

/// The workspace's skills named `release-notes`: id and source.
async fn release_notes_skills(f: &Fixture, workspace: &str) -> Vec<(String, String)> {
    let query = format!(r#"{{ skills(workspaceId: "{workspace}") {{ id name source }} }}"#);
    let data = f.gql(&query, json!({})).await.unwrap();
    data["skills"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|skill| skill["name"] == "release-notes")
        .map(|skill| {
            let field = |name: &str| skill[name].as_str().unwrap().to_string();
            (field("id"), field("source"))
        })
        .collect()
}

#[tokio::test]
async fn a_new_workspace_gets_the_rules_once_attached_to_no_agent() {
    let f = fixture(true).await;
    let created = f
        .gql(
            r#"mutation { createWorkspace(name: "Second", prefix: "SEC") { id } }"#,
            json!({}),
        )
        .await
        .unwrap_or_else(|error| panic!("createWorkspace was refused: {error}"));
    let second = created["createWorkspace"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let seeded = release_notes_skills(&f, &second).await;
    assert_eq!(seeded.len(), 1, "{seeded:?}");
    assert!(seeded[0].1.contains("## Highlights"));
    let attached = f
        .count("select count(*) from agent_skills a join skills s on s.id = a.skill_id where s.name = 'release-notes'")
        .await;
    assert_eq!(attached, 0, "the rules are attached to no agent");
    let marker = format!("release_notes_seeded:{second}");
    let marked: i64 = sqlx::query_scalar("select count(*) from meta where key = ?")
        .bind(marker)
        .fetch_one(&f.engine.db.pool)
        .await
        .unwrap();
    assert_eq!(marked, 1);
}

#[tokio::test]
async fn an_edited_skill_is_what_the_next_job_reads_and_a_deleted_one_falls_back() {
    let f = fixture(true).await;
    let create = format!(
        r#"mutation($source: String!) {{ createSkill(workspaceId: "{}", name: "release-notes", source: $source) {{ id }} }}"#,
        f.workspace
    );
    let source = "---\nname: release-notes\ndescription: Our rules.\n---\n\n# Release notes\n\nOUR OWN RULE: one sentence per change.\n";
    let made = f
        .gql(&create, json!({ "source": source }))
        .await
        .unwrap_or_else(|error| panic!("createSkill was refused: {error}"));
    let skill = made["createSkill"]["id"].as_str().unwrap().to_string();

    f.write(&[], false).await.unwrap();
    let job = f.claim().await;
    let prompt = job.payload["system_prompt"].as_str().unwrap();
    assert!(prompt.contains("OUR OWN RULE"), "{prompt}");
    assert!(
        !prompt.contains("## Highlights"),
        "the shipped text is not added"
    );
    f.answer(job.id, ANSWER).await;

    let delete = format!(r#"mutation {{ deleteSkill(id: "{skill}") }}"#);
    f.gql(&delete, json!({})).await.unwrap();
    f.write(&[f.tasks[2]], false).await.unwrap();
    let job = f.claim().await;
    let prompt = job.payload["system_prompt"].as_str().unwrap();
    assert!(!prompt.contains("OUR OWN RULE"), "{prompt}");
    assert!(prompt.contains("## Highlights"), "the shipped text is used");
    let workspace = f.workspace.to_string();
    assert!(
        release_notes_skills(&f, &workspace).await.is_empty(),
        "a deleted skill is not written again"
    );
}

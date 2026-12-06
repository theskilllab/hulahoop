use super::{CONTRACT, HOUSE_RULES, HOUSE_RULES_NAME};
use crate::db;
use crate::db::Db;
use crate::engine::Engine;
use crate::model::Agent;
use crate::model::Skill;
use crate::services::SkillService;
use std::path::PathBuf;
use std::{env, fs};
use uuid::Uuid;

struct World {
    engine: Engine,
    directory: PathBuf,
    workspace: Uuid,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

async fn world() -> World {
    let directory = env::temp_dir().join(format!("hulahoop-starter-{}", Uuid::now_v7()));
    let db = Db::open(&directory).await.unwrap();
    let workspace = db.seed_local().await.unwrap();
    World {
        engine: Engine::new(db),
        directory,
        workspace,
    }
}

impl World {
    async fn agent(&self, name: &str) -> Agent {
        let id = Uuid::now_v7();
        let now = db::now_rfc3339();
        sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','model-x',?,?)")
                .bind(id).bind(self.workspace).bind(name).bind(&now).bind(&now)
                .execute(&self.engine.db.pool).await.unwrap();
        sqlx::query_as("select * from agents where id = ?")
            .bind(id)
            .fetch_one(&self.engine.db.pool)
            .await
            .unwrap()
    }

    async fn rules(&self) -> Option<Skill> {
        SkillService::new(&self.engine.db)
            .list(self.workspace)
            .await
            .unwrap()
            .into_iter()
            .find(|skill| skill.name == HOUSE_RULES_NAME)
    }

    async fn carries(&self, agent: Uuid) -> Vec<String> {
        let skills = SkillService::new(&self.engine.db)
            .of_agent(agent)
            .await
            .unwrap();
        skills.into_iter().map(|skill| skill.name).collect()
    }
}

/// The contract is the server's and says nothing of which checks to run;
/// the starter rules say who runs the suite and who does not.
#[test]
fn the_contract_holds_the_protocol_and_the_starter_holds_the_policy() {
    for needle in [
        "record_verdict",
        "ask_question",
        "name_commit",
        "save_note",
        "search_notes",
        "$HULAHOOP_INPUT",
        "plan.md",
    ] {
        assert!(CONTRACT.contains(needle), "the contract lost {needle}");
    }
    assert!(!CONTRACT.contains("## House rules"));
    assert!(!CONTRACT.contains("must pass"));
    assert!(
        !CONTRACT.trim_start().starts_with("---"),
        "it is not a SKILL.md"
    );
    assert!(HOUSE_RULES.contains("whole test suite"));
    assert!(HOUSE_RULES.contains("only judges"));
    assert!(HOUSE_RULES.contains("does not run the whole suite"));
    assert!(HOUSE_RULES.contains("define the repository's environment"));
    for named in ["just", "direnv", "flake.nix"] {
        assert!(!HOUSE_RULES.contains(named), "the rules name {named}");
    }
}

/// A workspace starts with the house rules on every agent: a skill like
/// any other, offered by a description that says every turn reads it.
#[tokio::test]
async fn a_workspace_starts_with_house_rules_every_agent_reads() {
    let world = world().await;
    let developer = world.agent("Developer").await;
    let reviewer = world.agent("Reviewer").await;
    SkillService::new(&world.engine.db)
        .seed_house_rules(world.workspace, None)
        .await
        .unwrap();

    let rules = world.rules().await.expect("the starter skill");
    assert!(
        !rules.source.starts_with("---"),
        "the body is stored without front matter"
    );
    assert!(!rules.description.is_empty());
    for agent in [&developer, &reviewer] {
        assert_eq!(world.carries(agent.id).await, vec![HOUSE_RULES_NAME]);
    }

    let prompt = world
        .engine
        .compose_prompt(&reviewer, true, &[], "", "", None)
        .await
        .unwrap();
    assert!(prompt.starts_with("# Run contract"));
    let contract = prompt.find("record_verdict").expect("the contract");
    let offered = prompt.find("- `house-rules`").expect("the rules offered");
    assert!(contract < offered);
    assert!(prompt.contains("Read at the start of every turn"));
    assert!(
        !prompt.contains("only judges"),
        "the body is in the checkout, not the prompt"
    );
    let written = world.engine.skill_inputs(reviewer.id).await.unwrap();
    assert_eq!(written.len(), 1);
    assert!(written[0].body.contains("only judges"));
}

/// The contract reaches an agent that carries no skill at all.
#[tokio::test]
async fn an_agent_with_no_skills_still_reads_the_contract() {
    let world = world().await;
    let agent = world.agent("Loner").await;
    let prompt = world
        .engine
        .compose_prompt(&agent, true, &[], "", "", None)
        .await
        .unwrap();
    assert!(prompt.contains("record_verdict"));
    assert!(!prompt.contains("house-rules"));
}

/// The rules are the workspace's own once they exist: an edit, a detach
/// and a delete all survive a restart.
#[tokio::test]
async fn the_server_never_writes_the_rules_a_second_time() {
    let world = world().await;
    let developer = world.agent("Developer").await;
    let reviewer = world.agent("Reviewer").await;
    SkillService::new(&world.engine.db)
        .seed_house_rules(world.workspace, None)
        .await
        .unwrap();
    let rules = world.rules().await.unwrap();

    SkillService::new(&world.engine.db)
        .update(rules.id, None, None, Some("Ship on Fridays."))
        .await
        .unwrap();
    SkillService::new(&world.engine.db)
        .set_for_agent(reviewer.id, &[])
        .await
        .unwrap();
    SkillService::new(&world.engine.db)
        .seed_house_rules(world.workspace, None)
        .await
        .unwrap();
    let after = world.rules().await.unwrap();
    assert_eq!(after.source, "Ship on Fridays.");
    assert!(world.carries(reviewer.id).await.is_empty());
    assert_eq!(world.carries(developer.id).await, vec![HOUSE_RULES_NAME]);
    let written = world.engine.skill_inputs(developer.id).await.unwrap();
    assert_eq!(written[0].body, "Ship on Fridays.");

    // An agent made later starts with them while they exist...
    let architect = world.agent("Architect").await;
    SkillService::new(&world.engine.db)
        .seed_house_rules(world.workspace, Some(architect.id))
        .await
        .unwrap();
    assert_eq!(world.carries(architect.id).await, vec![HOUSE_RULES_NAME]);
    assert!(world.carries(reviewer.id).await.is_empty());

    // ...and a workspace that deleted them does not get them back.
    assert!(SkillService::new(&world.engine.db)
        .delete(rules.id)
        .await
        .unwrap());
    let tester = world.agent("Test Author").await;
    SkillService::new(&world.engine.db)
        .seed_house_rules(world.workspace, Some(tester.id))
        .await
        .unwrap();
    SkillService::new(&world.engine.db)
        .seed_house_rules(world.workspace, None)
        .await
        .unwrap();
    assert!(world.rules().await.is_none());
    assert!(world.carries(tester.id).await.is_empty());
}

/// A workspace from before this change has the contract stored as a
/// built-in skill. That row becomes the house rules, on the same agents.
#[tokio::test]
async fn an_old_built_in_contract_becomes_the_house_rules() {
    let world = world().await;
    let developer = world.agent("Developer").await;
    let reviewer = world.agent("Reviewer").await;
    let old = Uuid::now_v7();
    let now = db::now_rfc3339();
    sqlx::query("insert into skills (id, workspace_id, name, description, source, created_at, updated_at) values (?,?, 'run-contract', 'old', '# Run contract', ?, ?)")
            .bind(old).bind(world.workspace).bind(&now).bind(&now)
            .execute(&world.engine.db.pool).await.unwrap();
    sqlx::query("insert into agent_skills (agent_id, skill_id) values (?, ?)")
        .bind(developer.id)
        .bind(old)
        .execute(&world.engine.db.pool)
        .await
        .unwrap();

    SkillService::new(&world.engine.db)
        .seed_house_rules(world.workspace, None)
        .await
        .unwrap();
    let skills = SkillService::new(&world.engine.db)
        .list(world.workspace)
        .await
        .unwrap();
    assert_eq!(skills.len(), 1);
    let rules = &skills[0];
    assert_eq!((rules.id, rules.name.as_str()), (old, HOUSE_RULES_NAME));
    assert!(rules.source.contains("only judges"));
    assert_eq!(world.carries(developer.id).await, vec![HOUSE_RULES_NAME]);
    assert!(world.carries(reviewer.id).await.is_empty());
    // And it is now editable like any other.
    SkillService::new(&world.engine.db)
        .update(old, None, None, Some("Ours."))
        .await
        .unwrap();
    assert_eq!(world.rules().await.unwrap().source, "Ours.");
}

/// A workspace that already wrote a skill called house-rules keeps it. A
/// skill it also named like the old contract is its own, and stays on the
/// agents that carry it: the built-in row of that name is removed by the
/// migration that drops the flag (see `services/skills/tests/builtin_removed.rs`).
#[tokio::test]
async fn a_workspaces_own_house_rules_are_kept() {
    let world = world().await;
    let developer = world.agent("Developer").await;
    let own = SkillService::new(&world.engine.db)
        .create(world.workspace, "house-rules", "ours", "Never on Fridays.")
        .await
        .unwrap();
    let named_alike = SkillService::new(&world.engine.db)
        .create(world.workspace, "run-contract", "ours too", "How we run.")
        .await
        .unwrap();
    sqlx::query("insert into agent_skills (agent_id, skill_id) values (?, ?)")
        .bind(developer.id)
        .bind(named_alike.id)
        .execute(&world.engine.db.pool)
        .await
        .unwrap();
    SkillService::new(&world.engine.db)
        .seed_house_rules(world.workspace, None)
        .await
        .unwrap();
    let skills = SkillService::new(&world.engine.db)
        .list(world.workspace)
        .await
        .unwrap();
    assert_eq!(skills.len(), 2);
    assert_eq!(world.rules().await.unwrap().id, own.id);
    assert_eq!(world.rules().await.unwrap().source, "Never on Fridays.");
    assert_eq!(world.carries(developer.id).await, vec!["run-contract"]);
}

/// The repository's onboarding note sits between the agent's own
/// instructions and what it already knows; with none, the prompt has no
/// such section.
#[tokio::test]
async fn the_onboarding_note_has_its_own_section_in_the_prompt() {
    let world = world().await;
    let agent = world.agent("Developer").await;
    sqlx::query("update agents set agents_md = 'Write the tests first.' where id = ?")
        .bind(agent.id)
        .execute(&world.engine.db.pool)
        .await
        .unwrap();
    let agent: Agent = sqlx::query_as("select * from agents where id = ?")
        .bind(agent.id)
        .fetch_one(&world.engine.db.pool)
        .await
        .unwrap();
    let onboarding = "Run `just test`.\nOne test: `cargo test name`.";
    let prompt = world
        .engine
        .compose_prompt(
            &agent,
            true,
            &[],
            "- a note\n",
            &format!("\n{onboarding}\n\n"),
            None,
        )
        .await
        .unwrap();
    let how = prompt.find("# How you work").expect("the agent's section");
    let section = format!("# How to work in this repository\n\n{onboarding}\n");
    let here = prompt
        .find(&section)
        .unwrap_or_else(|| panic!("no onboarding section: {prompt}"));
    let known = prompt.find("# What you already know").expect("the index");
    assert!(how < here && here < known, "{prompt}");

    let plain = world
        .engine
        .compose_prompt(&agent, true, &[], "- a note\n", "", None)
        .await
        .unwrap();
    assert!(!plain.contains("# How to work in this repository"));
    assert_eq!(plain, prompt.replacen(&format!("\n{section}"), "", 1));
}

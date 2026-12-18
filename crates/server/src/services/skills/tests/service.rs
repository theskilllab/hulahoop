//! The skills service against a real database: orderings, the workspace
//! fence, the taken-name refusal and the house rules seeding.

use crate::db::{now_rfc3339, Db};
use crate::model::Skill;
use crate::services::agents::NewAgent;
use crate::services::testing::TestDb;
use crate::services::{AgentService, SkillService};
use crate::skills::{HOUSE_RULES_NAME, OLD_CONTRACT_SKILL};
use uuid::Uuid;

/// The service as it is written: the plan's acceptance grep over it.
const SOURCES: [(&str, &str); 2] = [
    ("skills.rs", include_str!("../../skills.rs")),
    ("skills/starter.rs", include_str!("../starter.rs")),
];

#[test]
fn no_sqlx_and_no_raw_statement_is_left_in_the_skills_service() {
    for (file, source) in SOURCES {
        let found: Vec<&str> = source.lines().filter(|l| l.contains("sqlx")).collect();
        assert!(found.is_empty(), "{file} still uses sqlx: {found:#?}");
        let raw: Vec<&str> = source
            .lines()
            .filter(|l| l.trim_start().starts_with("// Raw:"))
            .collect();
        assert!(raw.is_empty(), "{file} has a raw statement: {raw:#?}");
    }
}

async fn agent(db: &Db, workspace_id: Uuid, name: &str) -> Uuid {
    AgentService::new(db)
        .create(NewAgent {
            workspace_id,
            name,
            adapter: "pi",
            model: "model-x",
            connector: None,
        })
        .await
        .unwrap()
        .id
}

/// A skill row written as is, so its name keeps the case it is given.
async fn stored_skill(db: &Db, workspace_id: Uuid, name: &str) -> Uuid {
    let id = Uuid::now_v7();
    let now = now_rfc3339();
    sqlx::query("insert into skills (id, workspace_id, name, description, source, created_at, updated_at) values (?,?,?,'','body',?,?)")
        .bind(id)
        .bind(workspace_id)
        .bind(name)
        .bind(&now)
        .bind(&now)
        .execute(&db.pool)
        .await
        .unwrap();
    id
}

async fn attach(db: &Db, agent_id: Uuid, skill_id: Uuid) {
    sqlx::query("insert into agent_skills (agent_id, skill_id) values (?, ?)")
        .bind(agent_id)
        .bind(skill_id)
        .execute(&db.pool)
        .await
        .unwrap();
}

async fn other_workspace(db: &Db) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "insert into workspaces (id, name, slug, created_at) values (?, 'Other', 'other', ?)",
    )
    .bind(id)
    .bind(now_rfc3339())
    .execute(&db.pool)
    .await
    .unwrap();
    id
}

fn names(skills: &[Skill]) -> Vec<&str> {
    skills.iter().map(|s| s.name.as_str()).collect()
}

async fn carried(db: &Db, agent_id: Uuid) -> Vec<String> {
    SkillService::new(db)
        .of_agent(agent_id)
        .await
        .unwrap()
        .into_iter()
        .map(|s| s.name)
        .collect()
}

#[tokio::test]
async fn skills_are_listed_by_name_without_regard_to_case() {
    let (db, workspace) = TestDb::new("skills-order").await;
    let carrier = agent(&db, workspace, "Carrier").await;
    for name in ["Zeta", "alpha", "Beta"] {
        let skill = stored_skill(&db, workspace, name).await;
        attach(&db, carrier, skill).await;
    }
    let skills = SkillService::new(&db);

    assert_eq!(
        names(&skills.list(workspace).await.unwrap()),
        ["alpha", "Beta", "Zeta"]
    );
    assert_eq!(carried(&db, carrier).await, ["alpha", "Beta", "Zeta"]);
}

#[tokio::test]
async fn usage_names_each_skills_agents_in_name_order_within_the_workspace() {
    let (db, workspace) = TestDb::new("skills-usage").await;
    let shared = stored_skill(&db, workspace, "shared").await;
    let single = stored_skill(&db, workspace, "single").await;
    let mut ids = Vec::new();
    for name in ["bob", "Alice", "Carol"] {
        let id = agent(&db, workspace, name).await;
        attach(&db, id, shared).await;
        ids.push(id);
    }
    attach(&db, ids[0], single).await;
    let elsewhere = other_workspace(&db).await;
    let foreign = stored_skill(&db, elsewhere, "foreign").await;
    let stranger = agent(&db, elsewhere, "Stranger").await;
    attach(&db, stranger, foreign).await;

    let usage = SkillService::new(&db).usage(workspace).await.unwrap();

    assert_eq!(usage.len(), 2);
    let of = |skill: Uuid| usage.iter().find(|u| u.skill_id == skill).unwrap();
    assert_eq!(of(shared).agent_names, ["Alice", "bob", "Carol"]);
    assert_eq!(of(shared).agent_ids, [ids[1], ids[0], ids[2]]);
    assert_eq!(of(single).agent_names, ["bob"]);
    assert!(usage.iter().all(|u| u.skill_id != foreign));
}

#[tokio::test]
async fn an_agents_set_is_replaced_and_a_foreign_skill_leaves_it_as_it_was() {
    let (db, workspace) = TestDb::new("skills-set").await;
    let skills = SkillService::new(&db);
    let carrier = agent(&db, workspace, "Carrier").await;
    let mut made = Vec::new();
    for name in ["one", "two", "three"] {
        made.push(skills.create(workspace, name, "", "body").await.unwrap().id);
    }

    let set = skills
        .set_for_agent(carrier, &[made[0], made[1]])
        .await
        .unwrap();
    assert_eq!(names(&set), ["one", "two"]);
    let set = skills.set_for_agent(carrier, &[made[2]]).await.unwrap();
    assert_eq!(names(&set), ["three"]);

    let elsewhere = other_workspace(&db).await;
    let foreign = stored_skill(&db, elsewhere, "foreign").await;
    let refused = skills
        .set_for_agent(carrier, &[made[0], foreign])
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains("is not in this workspace"),
        "{refused}"
    );
    assert_eq!(carried(&db, carrier).await, ["three"]);
}

#[tokio::test]
async fn a_taken_name_is_refused_also_when_only_its_case_differs() {
    let (db, workspace) = TestDb::new("skills-taken").await;
    let skills = SkillService::new(&db);
    skills.create(workspace, "y", "", "body").await.unwrap();
    let again = skills.create(workspace, "y", "", "body").await.unwrap_err();
    assert_eq!(
        again.to_string(),
        "a skill named y already exists in this workspace"
    );

    stored_skill(&db, workspace, "X").await;
    let cased = skills.create(workspace, "x", "", "body").await.unwrap_err();
    assert_eq!(
        cased.to_string(),
        "a skill named x already exists in this workspace"
    );
}

async fn marker(db: &Db, workspace_id: Uuid) -> Option<String> {
    sqlx::query_scalar("select value from meta where key = ?")
        .bind(format!("house_rules_seeded:{workspace_id}"))
        .fetch_optional(&db.pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn house_rules_go_to_every_agent_once_and_then_only_to_a_new_one() {
    let (db, workspace) = TestDb::new("skills-seed").await;
    let skills = SkillService::new(&db);
    let first = agent(&db, workspace, "First").await;
    let second = agent(&db, workspace, "Second").await;
    assert_eq!(marker(&db, workspace).await, None);

    skills.seed_house_rules(workspace, None).await.unwrap();
    assert!(marker(&db, workspace).await.is_some());
    assert_eq!(carried(&db, first).await, [HOUSE_RULES_NAME]);
    assert_eq!(carried(&db, second).await, [HOUSE_RULES_NAME]);

    let passed = agent(&db, workspace, "Passed").await;
    let left_out = agent(&db, workspace, "LeftOut").await;
    skills
        .seed_house_rules(workspace, Some(passed))
        .await
        .unwrap();
    assert_eq!(carried(&db, passed).await, [HOUSE_RULES_NAME]);
    assert!(carried(&db, left_out).await.is_empty());
    // Asked again for the same agent: it still carries it once.
    skills
        .seed_house_rules(workspace, Some(passed))
        .await
        .unwrap();
    assert_eq!(carried(&db, passed).await, [HOUSE_RULES_NAME]);

    let rules = skills.named(workspace, HOUSE_RULES_NAME).await.unwrap();
    assert!(skills.delete(rules.unwrap().id).await.unwrap());
    let late = agent(&db, workspace, "Late").await;
    skills
        .seed_house_rules(workspace, Some(late))
        .await
        .unwrap();
    assert!(skills.list(workspace).await.unwrap().is_empty());
    assert!(carried(&db, late).await.is_empty());
}

#[tokio::test]
async fn the_old_contract_skill_becomes_the_house_rules_and_keeps_its_agents() {
    let (db, workspace) = TestDb::new("skills-contract").await;
    let skills = SkillService::new(&db);
    let reader = agent(&db, workspace, "Reader").await;
    let other = agent(&db, workspace, "Other").await;
    let old = stored_skill(&db, workspace, OLD_CONTRACT_SKILL).await;
    attach(&db, reader, old).await;

    skills.seed_house_rules(workspace, None).await.unwrap();

    let listed = skills.list(workspace).await.unwrap();
    assert_eq!(names(&listed), [HOUSE_RULES_NAME]);
    assert_eq!(listed[0].id, old);
    assert_ne!(listed[0].source, "body");
    assert_eq!(carried(&db, reader).await, [HOUSE_RULES_NAME]);
    assert!(carried(&db, other).await.is_empty());
    assert!(marker(&db, workspace).await.is_some());
}

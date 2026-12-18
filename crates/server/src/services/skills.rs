//! Skills: knowledge written once and attached to the agents that need it.

use crate::db::{now_rfc3339, Db};
use crate::model::{Skill, SkillUsage};
use crate::services::{AgentService, SettingService};
use crate::skills::{HOUSE_RULES, HOUSE_RULES_NAME, OLD_CONTRACT_SKILL};
use anyhow::{anyhow, bail, Result};
use hulahoop_entity::prelude::{AgentSkills, Agents, Skills};
use hulahoop_entity::skills::{ActiveModel, Column, Relation};
use hulahoop_entity::{agent_skills, agents};
use sea_orm::sea_query::{Expr, ExprTrait, OnConflict, Query, SimpleExpr};
use sea_orm::ActiveValue::Set;
use sea_orm::{
    ColumnTrait, ConnectionTrait, EntityTrait, IntoSimpleExpr, JoinType, Order, QueryFilter,
    QueryOrder, QuerySelect, RelationTrait, SqlErr, TransactionTrait,
};
use uuid::Uuid;

mod rows;
mod starter;

pub(crate) use starter::shipped_release_notes;

/// Every read and write of a skill and of which agents carry it. It holds
/// the database; what it returns is plain data.
pub struct SkillService<'a> {
    db: &'a Db,
}

impl<'a> SkillService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// Give a workspace the house rules it starts with, once. Runs at startup
    /// and when an agent is created; `new_agent` is that agent.
    ///
    /// The first time, every agent gets the skill. A workspace that still has
    /// the old built-in contract skill keeps its attachments: that row becomes
    /// the house rules. After that the skill is the workspace's own, so a
    /// later call only gives it to a newly created agent, and only while the
    /// skill still exists. An edit, a detach or a delete is never undone.
    pub async fn seed_house_rules(
        &self,
        workspace_id: Uuid,
        new_agent: Option<Uuid>,
    ) -> Result<()> {
        let now = now_rfc3339();
        let marker = format!("house_rules_seeded:{workspace_id}");
        let settings = SettingService::new(self.db);
        if settings.get(&marker).await?.is_some() {
            if let (Some(agent), Some(skill)) = (
                new_agent,
                self.named_id(workspace_id, HOUSE_RULES_NAME).await?,
            ) {
                self.attach(agent, skill).await?;
            }
            return Ok(());
        }

        let (_, description, body) = split_front_matter(HOUSE_RULES_NAME, "", HOUSE_RULES);
        let old = self.named_id(workspace_id, OLD_CONTRACT_SKILL).await?;
        let own = self.named_id(workspace_id, HOUSE_RULES_NAME).await?;
        match (own, old) {
            // The workspace already wrote its own. A skill it also named
            // like the old contract is its own too, and stays.
            (Some(_), _) => {}
            // The agents that read the contract read the house rules instead.
            (None, Some(old)) => {
                self.rewrite(old, HOUSE_RULES_NAME, &description, &body, &now)
                    .await?;
            }
            (None, None) => {
                let id = Uuid::now_v7();
                Skills::insert(new_skill(
                    id,
                    workspace_id,
                    HOUSE_RULES_NAME,
                    &description,
                    &body,
                    &now,
                ))
                .exec_without_returning(&self.db.orm)
                .await?;
                self.attach_to_every_agent(workspace_id, id).await?;
            }
        }
        settings.set_if_absent(&marker, &now).await?;
        Ok(())
    }

    pub async fn list(&self, workspace_id: Uuid) -> Result<Vec<Skill>> {
        Skills::find()
            .filter(Column::WorkspaceId.eq(workspace_id))
            .order_by(nocase(Column::Name), Order::Asc)
            .all(&self.db.orm)
            .await?
            .into_iter()
            .map(Skill::try_from)
            .collect()
    }

    pub async fn create(
        &self,
        workspace_id: Uuid,
        name: &str,
        description: &str,
        source: &str,
    ) -> Result<Skill> {
        // A `SKILL.md` pasted whole carries its own name and description. They are
        // the import format: what the front matter says becomes the row, and the
        // body is kept as the markdown alone, so there is one place a skill's name
        // is written and one place it is read from.
        let (name, description, source) = split_front_matter(name, description, source);
        let name = check_name(&name)?;
        let id = Uuid::now_v7();
        let now = now_rfc3339();
        let row = new_skill(
            id,
            workspace_id,
            &name,
            description.trim(),
            source.trim(),
            &now,
        );
        let inserted = Skills::insert(row)
            .exec_without_returning(&self.db.orm)
            .await;
        match inserted {
            Ok(_) => {}
            // The name is the checkout directory, so a second skill with the same
            // one would overwrite the first's file. Say which name is taken.
            Err(error) if matches!(error.sql_err(), Some(SqlErr::UniqueConstraintViolation(_))) => {
                bail!("a skill named {name} already exists in this workspace")
            }
            Err(error) => return Err(error.into()),
        }
        self.get(id).await
    }

    pub async fn update(
        &self,
        id: Uuid,
        name: Option<&str>,
        description: Option<&str>,
        source: Option<&str>,
    ) -> Result<Skill> {
        let skill = self
            .find(id)
            .await?
            .ok_or_else(|| anyhow!("skill {id} not found"))?;
        let (name, description, source) = split_front_matter(
            name.unwrap_or(&skill.name),
            description.unwrap_or(&skill.description),
            source.unwrap_or(&skill.source),
        );
        let name = check_name(&name)?;
        self.rewrite(id, &name, description.trim(), source.trim(), &now_rfc3339())
            .await?;
        self.get(id).await
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let done = Skills::delete_by_id(id).exec(&self.db.orm).await?;
        Ok(done.rows_affected > 0)
    }

    /// The skills an agent carries, in name order.
    pub async fn of_agent(&self, agent_id: Uuid) -> Result<Vec<Skill>> {
        Skills::find()
            .join(JoinType::InnerJoin, Relation::AgentSkills.def())
            .filter(agent_skills::Column::AgentId.eq(agent_id))
            .order_by(nocase(Column::Name), Order::Asc)
            .all(&self.db.orm)
            .await?
            .into_iter()
            .map(Skill::try_from)
            .collect()
    }

    /// Replace an agent's skill set. Skills from another workspace are refused,
    /// because a skill is that workspace's knowledge.
    pub async fn set_for_agent(&self, agent_id: Uuid, skill_ids: &[Uuid]) -> Result<Vec<Skill>> {
        let agent = AgentService::new(self.db).find(agent_id).await?;
        let Some(agent) = agent else {
            bail!("no agent {agent_id}");
        };
        let workspace_id = agent.workspace_id;
        // One transaction: a skill from another workspace must not be able to leave
        // an agent carrying nothing at all.
        let txn = self.db.orm.begin().await?;
        for skill_id in skill_ids {
            let owned: Option<Uuid> = Skills::find()
                .select_only()
                .column(Column::Id)
                .filter(Column::Id.eq(*skill_id))
                .filter(Column::WorkspaceId.eq(workspace_id))
                .into_tuple()
                .one(&txn)
                .await?;
            if owned.is_none() {
                bail!("skill {skill_id} is not in this workspace");
            }
        }
        AgentSkills::delete_many()
            .filter(agent_skills::Column::AgentId.eq(agent_id))
            .exec(&txn)
            .await?;
        for skill_id in skill_ids {
            AgentSkills::insert(attachment(agent_id, *skill_id))
                .exec_without_returning(&txn)
                .await?;
        }
        txn.commit().await?;
        self.of_agent(agent_id).await
    }

    /// Which agents carry each of the workspace's skills. The library is only
    /// worth reading if you can see where a skill is already loaded.
    pub async fn usage(&self, workspace_id: Uuid) -> Result<Vec<SkillUsage>> {
        let rows: Vec<(Uuid, Uuid, String)> = AgentSkills::find()
            .select_only()
            .column(agent_skills::Column::SkillId)
            .column(agents::Column::Id)
            .column(agents::Column::Name)
            .join(JoinType::InnerJoin, agent_skills::Relation::Agents.def())
            .join(JoinType::InnerJoin, agent_skills::Relation::Skills.def())
            .filter(Column::WorkspaceId.eq(workspace_id))
            .order_by(nocase(agents::Column::Name), Order::Asc)
            .into_tuple()
            .all(&self.db.orm)
            .await?;
        let mut usage: Vec<SkillUsage> = Vec::new();
        for (skill_id, agent_id, agent_name) in rows {
            match usage.iter_mut().find(|entry| entry.skill_id == skill_id) {
                Some(entry) => {
                    entry.agent_ids.push(agent_id);
                    entry.agent_names.push(agent_name);
                }
                None => usage.push(SkillUsage {
                    skill_id,
                    agent_ids: vec![agent_id],
                    agent_names: vec![agent_name],
                }),
            }
        }
        Ok(usage)
    }

    async fn find(&self, id: Uuid) -> Result<Option<Skill>> {
        Skills::find_by_id(id)
            .one(&self.db.orm)
            .await?
            .map(Skill::try_from)
            .transpose()
    }

    async fn get(&self, id: Uuid) -> Result<Skill> {
        self.find(id)
            .await?
            .ok_or_else(|| anyhow!("skill {id} not found"))
    }

    /// The id of the workspace's skill called `name`, if it has one.
    async fn named_id(&self, workspace_id: Uuid, name: &str) -> Result<Option<Uuid>> {
        Ok(Skills::find()
            .select_only()
            .column(Column::Id)
            .filter(Column::WorkspaceId.eq(workspace_id))
            .filter(Column::Name.eq(name))
            .into_tuple()
            .one(&self.db.orm)
            .await?)
    }

    async fn rewrite(
        &self,
        id: Uuid,
        name: &str,
        description: &str,
        source: &str,
        now: &str,
    ) -> Result<()> {
        Skills::update_many()
            .col_expr(Column::Name, Expr::val(name))
            .col_expr(Column::Description, Expr::val(description))
            .col_expr(Column::Source, Expr::val(source))
            .col_expr(Column::UpdatedAt, Expr::val(now))
            .filter(Column::Id.eq(id))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Give an agent a skill, unless it already carries it.
    async fn attach(&self, agent_id: Uuid, skill_id: Uuid) -> Result<()> {
        AgentSkills::insert(attachment(agent_id, skill_id))
            .on_conflict_do_nothing()
            .exec_without_returning(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Give every agent of the workspace a skill, in one statement so an
    /// agent created meanwhile is not missed.
    async fn attach_to_every_agent(&self, workspace_id: Uuid, skill_id: Uuid) -> Result<()> {
        let agent_ids = Query::select()
            .column(agents::Column::Id)
            .expr(Expr::val(skill_id))
            .from(Agents)
            .and_where(Expr::col(agents::Column::WorkspaceId).eq(workspace_id))
            .to_owned();
        let insert = Query::insert()
            .into_table(AgentSkills)
            .columns([agent_skills::Column::AgentId, agent_skills::Column::SkillId])
            .select_from(agent_ids)?
            .on_conflict(
                OnConflict::columns([agent_skills::Column::AgentId, agent_skills::Column::SkillId])
                    .do_nothing()
                    .to_owned(),
            )
            .to_owned();
        self.db.orm.execute(&insert).await?;
        Ok(())
    }
}

/// A column compared the way SQLite's `collate nocase` does: ASCII case
/// ignored. The query builder has no name for a collation, and as a custom
/// operator it puts the collation's name in brackets, which SQLite refuses;
/// `?` is where SQLite's builder writes the column.
fn nocase<C: IntoSimpleExpr>(column: C) -> SimpleExpr {
    Expr::cust_with_expr("? collate nocase", column.into_simple_expr())
}

/// A skill row, for the three places that insert one.
fn new_skill(
    id: Uuid,
    workspace_id: Uuid,
    name: &str,
    description: &str,
    source: &str,
    now: &str,
) -> ActiveModel {
    ActiveModel {
        id: Set(id),
        workspace_id: Set(workspace_id),
        name: Set(name.to_string()),
        description: Set(description.to_string()),
        source: Set(source.to_string()),
        created_at: Set(now.to_string()),
        updated_at: Set(now.to_string()),
    }
}

fn attachment(agent_id: Uuid, skill_id: Uuid) -> agent_skills::ActiveModel {
    agent_skills::ActiveModel {
        agent_id: Set(agent_id),
        skill_id: Set(skill_id),
    }
}

/// A skill's name is its directory in the checkout, so it has to survive being a
/// path: lowercase, hyphenated, no spaces. Two names that differ only in case are
/// one name, and the index that enforces that says the same.
fn check_name(name: &str) -> Result<String> {
    let clean = name.trim().to_lowercase().replace(' ', "-");
    if clean.is_empty() {
        bail!("a skill needs a name");
    }
    if !clean
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
    {
        bail!("a skill name is lowercase words joined by hyphens: {clean}");
    }
    Ok(clean)
}

/// Take a pasted `SKILL.md` apart: the front matter wins over whatever the caller
/// typed, and the body is what the agent reads.
fn split_front_matter(name: &str, description: &str, source: &str) -> (String, String, String) {
    let text = source.trim_start();
    let Some(rest) = text.strip_prefix("---") else {
        return (name.to_string(), description.to_string(), text.to_string());
    };
    let Some(end) = rest.find("\n---") else {
        return (name.to_string(), description.to_string(), text.to_string());
    };
    let front = &rest[..end];
    let mut found_name = None;
    let mut found_description = None;
    for line in front.lines() {
        let (key, value) = match line.split_once(':') {
            Some(pair) => pair,
            None => continue,
        };
        let value = value
            .trim()
            .trim_matches('"')
            .trim_matches('\'')
            .to_string();
        match key.trim() {
            "name" => found_name = Some(value),
            "description" => found_description = Some(value),
            _ => {}
        }
    }
    let body = rest[end + 4..].trim().to_string();
    (
        found_name.unwrap_or_else(|| name.to_string()),
        found_description.unwrap_or_else(|| description.to_string()),
        body,
    )
}

#[cfg(test)]
mod tests;

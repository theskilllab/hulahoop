//! Skills: knowledge written once and attached to the agents that need it.

use crate::db::{now_rfc3339, Db};
use crate::model::{Skill, SkillUsage};
use crate::services::AgentService;
use crate::skills::{HOUSE_RULES, HOUSE_RULES_NAME, OLD_CONTRACT_SKILL};
use anyhow::{anyhow, bail, Result};
use uuid::Uuid;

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
        let seeded: Option<(String,)> = sqlx::query_as("select value from meta where key = ?")
            .bind(&marker)
            .fetch_optional(&self.db.pool)
            .await?;
        let named = |name: &'static str| async move {
            sqlx::query_as::<_, (Uuid,)>(
                "select id from skills where workspace_id = ? and name = ? limit 1",
            )
            .bind(workspace_id)
            .bind(name)
            .fetch_optional(&self.db.pool)
            .await
            .map(|row| row.map(|(id,)| id))
        };
        if seeded.is_some() {
            if let (Some(agent), Some(skill)) = (new_agent, named(HOUSE_RULES_NAME).await?) {
                sqlx::query(
                    "insert or ignore into agent_skills (agent_id, skill_id) values (?, ?)",
                )
                .bind(agent)
                .bind(skill)
                .execute(&self.db.pool)
                .await?;
            }
            return Ok(());
        }

        let (_, description, body) = split_front_matter(HOUSE_RULES_NAME, "", HOUSE_RULES);
        let old = named(OLD_CONTRACT_SKILL).await?;
        let own = named(HOUSE_RULES_NAME).await?;
        match (own, old) {
            // The workspace already wrote its own: the old contract row just goes.
            (Some(_), Some(old)) => {
                sqlx::query("delete from agent_skills where skill_id = ?")
                    .bind(old)
                    .execute(&self.db.pool)
                    .await?;
                sqlx::query("delete from skills where id = ? and builtin = 1")
                    .bind(old)
                    .execute(&self.db.pool)
                    .await?;
            }
            (Some(_), None) => {}
            // The agents that read the contract read the house rules instead.
            (None, Some(old)) => {
                sqlx::query(
                    "update skills set name = ?, description = ?, source = ?, builtin = 0,
                        updated_at = ? where id = ?",
                )
                .bind(HOUSE_RULES_NAME)
                .bind(&description)
                .bind(&body)
                .bind(&now)
                .bind(old)
                .execute(&self.db.pool)
                .await?;
            }
            (None, None) => {
                let id = Uuid::now_v7();
                sqlx::query(
                    "insert into skills (id, workspace_id, name, description, source, created_at, updated_at)
                     values (?, ?, ?, ?, ?, ?, ?)",
                )
                .bind(id)
                .bind(workspace_id)
                .bind(HOUSE_RULES_NAME)
                .bind(&description)
                .bind(&body)
                .bind(&now)
                .bind(&now)
                .execute(&self.db.pool)
                .await?;
                sqlx::query(
                    "insert or ignore into agent_skills (agent_id, skill_id)
                     select id, ? from agents where workspace_id = ?",
                )
                .bind(id)
                .bind(workspace_id)
                .execute(&self.db.pool)
                .await?;
            }
        }
        sqlx::query("insert or ignore into meta (key, value) values (?, ?)")
            .bind(&marker)
            .bind(&now)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    pub async fn list(&self, workspace_id: Uuid) -> Result<Vec<Skill>> {
        Ok(sqlx::query_as::<_, Skill>(
            "select * from skills where workspace_id = ? order by name collate nocase",
        )
        .bind(workspace_id)
        .fetch_all(&self.db.pool)
        .await?)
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
        sqlx::query(
            "insert into skills (id, workspace_id, name, description, source, created_at, updated_at) \
             values (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(workspace_id)
        .bind(&name)
        .bind(description.trim())
        .bind(source.trim())
        .bind(&now)
        .bind(&now)
        .execute(&self.db.pool)
        .await
        .map_err(|error| {
            // The name is the checkout directory, so a second skill with the same
            // one would overwrite the first's file. Say which name is taken.
            if error.to_string().contains("UNIQUE constraint failed") {
                anyhow!("a skill named {name} already exists in this workspace")
            } else {
                error.into()
            }
        })?;
        Ok(
            sqlx::query_as::<_, Skill>("select * from skills where id = ?")
                .bind(id)
                .fetch_one(&self.db.pool)
                .await?,
        )
    }

    pub async fn update(
        &self,
        id: Uuid,
        name: Option<&str>,
        description: Option<&str>,
        source: Option<&str>,
    ) -> Result<Skill> {
        let skill: Skill = sqlx::query_as("select * from skills where id = ?")
            .bind(id)
            .fetch_optional(&self.db.pool)
            .await?
            .ok_or_else(|| anyhow!("skill {id} not found"))?;
        let (name, description, source) = split_front_matter(
            name.unwrap_or(&skill.name),
            description.unwrap_or(&skill.description),
            source.unwrap_or(&skill.source),
        );
        let name = check_name(&name)?;
        sqlx::query(
            "update skills set name = ?, description = ?, source = ?, updated_at = ? where id = ?",
        )
        .bind(name)
        .bind(description.trim())
        .bind(source.trim())
        .bind(now_rfc3339())
        .bind(id)
        .execute(&self.db.pool)
        .await?;
        Ok(
            sqlx::query_as::<_, Skill>("select * from skills where id = ?")
                .bind(id)
                .fetch_one(&self.db.pool)
                .await?,
        )
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let done = sqlx::query("delete from skills where id = ?")
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    /// The skills an agent carries, in name order.
    pub async fn of_agent(&self, agent_id: Uuid) -> Result<Vec<Skill>> {
        Ok(sqlx::query_as::<_, Skill>(
            "select s.* from skills s join agent_skills a on a.skill_id = s.id \
             where a.agent_id = ? order by s.name collate nocase",
        )
        .bind(agent_id)
        .fetch_all(&self.db.pool)
        .await?)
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
        let mut tx = self.db.pool.begin().await?;
        for skill_id in skill_ids {
            let owned: Option<(Uuid,)> =
                sqlx::query_as("select id from skills where id = ? and workspace_id = ?")
                    .bind(skill_id)
                    .bind(workspace_id)
                    .fetch_optional(&mut *tx)
                    .await?;
            if owned.is_none() {
                bail!("skill {skill_id} is not in this workspace");
            }
        }
        sqlx::query("delete from agent_skills where agent_id = ?")
            .bind(agent_id)
            .execute(&mut *tx)
            .await?;
        for skill_id in skill_ids {
            sqlx::query("insert into agent_skills (agent_id, skill_id) values (?, ?)")
                .bind(agent_id)
                .bind(skill_id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        self.of_agent(agent_id).await
    }

    /// Which agents carry each of the workspace's skills. The library is only
    /// worth reading if you can see where a skill is already loaded.
    pub async fn usage(&self, workspace_id: Uuid) -> Result<Vec<SkillUsage>> {
        let rows: Vec<(Uuid, Uuid, String)> = sqlx::query_as(
            "select a.skill_id, g.id, g.name \
             from agent_skills a \
             join agents g on g.id = a.agent_id \
             join skills s on s.id = a.skill_id \
             where s.workspace_id = ? \
             order by g.name collate nocase",
        )
        .bind(workspace_id)
        .fetch_all(&self.db.pool)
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

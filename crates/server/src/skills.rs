//! Skills: knowledge written once and attached to the agents that need it.

use uuid::Uuid;

use crate::engine::Engine;
use crate::model::{Skill, SkillUsage};

/// The contract every turn has to read: what the server hands over, the
/// tools a turn ends through, and how a turn ends. It is the server's own text and part
/// of every prompt; it is not a skill, and nobody attaches or edits it.
pub const CONTRACT: &str = include_str!("../skills/run-contract.md");
/// What the contract was called while it was stored as a built-in skill.
const OLD_CONTRACT_SKILL: &str = "run-contract";

/// The rules a workspace starts with: which checks a turn runs before it ends
/// and what it never edits. An ordinary skill from the moment it is created:
/// a person edits it, detaches it or deletes it, and the server never writes
/// it again.
pub const HOUSE_RULES: &str = include_str!("../skills/house-rules.md");
pub const HOUSE_RULES_NAME: &str = "house-rules";

/// Hulahoop's guidance for using its MCP tools inside a run: a word-for-word
/// copy of `skills/hulahoop/SKILL.md` in `theskilllab/hulahoop-extensions`.
/// The runner hands it to every Pi and Claude Code run; it is not a skill row,
/// so nobody edits or detaches it.
pub const TOOLS_SKILL: &str = include_str!("../skills/hulahoop.md");

/// Told to every agent whose task has no repository. The run contract covers the
/// same case; this says it for the turn at hand, so nothing hinges on the agent
/// noticing a null in `input.json`.
pub const NO_REPOSITORY: &str = "# This task has no repository

This task belongs to no repository, so there is no checkout. Your working \
directory is an empty scratch directory that is yours for this turn only and is \
deleted when the turn ends. Work there freely. There is nothing to commit, no \
pull request, and no suite to run; skip any rule about the suite. \
Your result is your final message: put the answer, the findings or the \
deliverable in it. If you produce a file a person needs, copy it into \
`$HULAHOOP_ARTIFACT_DIR` (kept with the run) or attach it to the task if your \
tools allow it, name it in the summary, and include its content when it is \
short. End the turn through the tools, as for any turn.";

/// Told to a turn whose task has no repository yet because its project has
/// several: the turn chooses. The repositories follow this text, one per line.
pub const CHOOSE_REPOSITORY: &str = "# This task has no repository yet: you choose it

This task's project has more than one repository and nobody picked one. Choosing \
is part of this turn. You have no checkout: your working directory is an empty \
scratch directory, deleted when the turn ends, and there is nothing to commit and \
no suite to run. Read the code through the reference copies listed as \
`project_repos` in the input. The repositories:";

/// What a choosing turn does once it has read the list.
const CHOOSE_REPOSITORY_HOW: &str =
    "Do your turn's work as usual (a plan goes in `plan.md`), then call \
`choose_repository` with the repository's name and a one-line reason before you \
end the turn. If the task's description, a comment or an answer names the \
repository, choose that one. An unknown name is refused with the valid names. If \
the work belongs in none of them, or you cannot tell, do not guess: call \
`ask_question` and name the repositories. The choice takes effect when your turn \
ends with a verdict; every later turn gets a checkout there. A turn that ends \
with a verdict and no choice leaves the task blocked for a person. If the work \
needs changes in more than one repository, choose the one this task works in and \
list the others in `others`, each with its part of the plan and whether it merges \
`before` or `after` this task. Hulahoop files a backlog task for each, and a \
person starts it. A task never changes two repositories, and there is no text \
marker for this.";

impl Engine {
    /// Give a workspace the house rules it starts with, once. Runs at startup
    /// and when an agent is created; `new_agent` is that agent.
    ///
    /// The first time, every agent gets the skill. A workspace that still has
    /// the old built-in contract skill keeps its attachments: that row becomes
    /// the house rules. After that the skill is the workspace's own, so a
    /// later call only gives it to a newly created agent, and only while the
    /// skill still exists. An edit, a detach or a delete is never undone.
    pub async fn seed_starter_skills(
        &self,
        workspace_id: Uuid,
        new_agent: Option<Uuid>,
    ) -> anyhow::Result<()> {
        let now = crate::db::now_rfc3339();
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

    pub async fn skills(&self, workspace_id: Uuid) -> anyhow::Result<Vec<Skill>> {
        Ok(sqlx::query_as::<_, Skill>(
            "select * from skills where workspace_id = ? order by name collate nocase",
        )
        .bind(workspace_id)
        .fetch_all(&self.db.pool)
        .await?)
    }

    pub async fn create_skill(
        &self,
        workspace_id: Uuid,
        name: &str,
        description: &str,
        source: &str,
    ) -> anyhow::Result<Skill> {
        // A `SKILL.md` pasted whole carries its own name and description. They are
        // the import format: what the front matter says becomes the row, and the
        // body is kept as the markdown alone, so there is one place a skill's name
        // is written and one place it is read from.
        let (name, description, source) = split_front_matter(name, description, source);
        let name = check_name(&name)?;
        let id = Uuid::now_v7();
        let now = crate::db::now_rfc3339();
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
                anyhow::anyhow!("a skill named {name} already exists in this workspace")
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

    pub async fn update_skill(
        &self,
        id: Uuid,
        name: Option<&str>,
        description: Option<&str>,
        source: Option<&str>,
    ) -> anyhow::Result<Skill> {
        let skill: Skill = sqlx::query_as("select * from skills where id = ?")
            .bind(id)
            .fetch_optional(&self.db.pool)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Issue not found"))?;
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
        .bind(crate::db::now_rfc3339())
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

    pub async fn delete_skill(&self, id: Uuid) -> anyhow::Result<bool> {
        let done = sqlx::query("delete from skills where id = ?")
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    /// The skills an agent carries, in name order.
    pub async fn agent_skills(&self, agent_id: Uuid) -> anyhow::Result<Vec<Skill>> {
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
    pub async fn set_agent_skills(
        &self,
        agent_id: Uuid,
        skill_ids: &[Uuid],
    ) -> anyhow::Result<Vec<Skill>> {
        let workspace: Option<(Uuid,)> =
            sqlx::query_as("select workspace_id from agents where id = ?")
                .bind(agent_id)
                .fetch_optional(&self.db.pool)
                .await?;
        let Some((workspace_id,)) = workspace else {
            anyhow::bail!("no agent {agent_id}");
        };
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
                anyhow::bail!("skill {skill_id} is not in this workspace");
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
        self.agent_skills(agent_id).await
    }

    pub async fn set_agent_instructions(
        &self,
        agent_id: Uuid,
        agents_md: &str,
    ) -> anyhow::Result<()> {
        sqlx::query("update agents set agents_md = ?, updated_at = ? where id = ?")
            .bind(agents_md)
            .bind(crate::db::now_rfc3339())
            .bind(agent_id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// The skills that have to be written into a checkout before a run.
    pub async fn skill_inputs(
        &self,
        agent_id: Uuid,
    ) -> anyhow::Result<Vec<hulahoop_core::runspec::SkillInput>> {
        Ok(self
            .agent_skills(agent_id)
            .await?
            .into_iter()
            .map(|skill| hulahoop_core::runspec::SkillInput {
                name: skill.name,
                description: skill.description,
                body: skill.source,
            })
            .collect())
    }

    /// What the agent is told before it starts.
    ///
    /// The run contract comes first and in full: a turn that never reads it
    /// does not know it ends through Hulahoop's tools. It is the server's
    /// text, the same for every agent. The agent's own instructions follow,
    /// because they say what this person does rather than what the loop needs.
    /// The attached skills are named by their description only — the
    /// runner writes them into the checkout, and the harness opens the one that
    /// fits the work. Inlining every body would spend the same context on the
    /// four skills this task never needed.
    ///
    /// `has_repo` is false for a task with no repository: the agent is told it
    /// works in an empty scratch directory and reports through its summary.
    /// `choose_from` lists the repositories when the turn has to choose one;
    /// it is told so instead. `memory_index` is the rendered memory index,
    /// empty when there is none.
    pub async fn compose_prompt(
        &self,
        agent: &crate::model::Agent,
        has_repo: bool,
        choose_from: &[crate::model::Repo],
        memory_index: &str,
    ) -> anyhow::Result<String> {
        let skills = self.agent_skills(agent.id).await?;
        let mut prompt = String::new();
        prompt.push_str(CONTRACT.trim());
        prompt.push_str("\n\n");
        if !choose_from.is_empty() {
            prompt.push_str(&format!(
                "{CHOOSE_REPOSITORY}\n\n{}\n\n{CHOOSE_REPOSITORY_HOW}\n\n",
                crate::repo_choice::repository_lines(choose_from)
            ));
        } else if !has_repo {
            prompt.push_str(NO_REPOSITORY);
            prompt.push_str("\n\n");
        }
        if !agent.agents_md.trim().is_empty() {
            prompt.push_str("# How you work\n\n");
            prompt.push_str(agent.agents_md.trim());
            prompt.push('\n');
        }
        if !memory_index.is_empty() {
            prompt.push_str("\n# What you already know\n\n");
            prompt.push_str(memory_index);
        }
        let carried = &skills;
        if !carried.is_empty() {
            prompt.push_str("\n# Skills you carry\n\n");
            prompt.push_str(
                "Each one is a `SKILL.md` in the checkout. Read the file when its description matches the work; you do not need the others.\n\n",
            );
            for skill in carried {
                prompt.push_str(&format!(
                    "- `{}` — {} (.hulahoop/skills/{}/SKILL.md)\n",
                    skill.name,
                    skill.description.trim(),
                    hulahoop_core::slugify(&skill.name)
                ));
            }
        }
        Ok(prompt)
    }

    /// Which agents carry each of the workspace's skills. The library is only
    /// worth reading if you can see where a skill is already loaded.
    pub async fn skill_usage(&self, workspace_id: Uuid) -> anyhow::Result<Vec<SkillUsage>> {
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

    /// Prompt provenance: the hash now covers the role prompt and everything the
    /// agent was told, so two runs with different instructions never share a id.
    pub fn prompt_revision(&self, prompt: &str) -> String {
        crate::db::sha256_hex(prompt.as_bytes())
    }
}

/// A skill's name is its directory in the checkout, so it has to survive being a
/// path: lowercase, hyphenated, no spaces. Two names that differ only in case are
/// one name, and the index that enforces that says the same.
fn check_name(name: &str) -> anyhow::Result<String> {
    let clean = name.trim().to_lowercase().replace(' ', "-");
    if clean.is_empty() {
        anyhow::bail!("a skill needs a name");
    }
    if !clean
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
    {
        anyhow::bail!("a skill name is lowercase words joined by hyphens: {clean}");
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
mod skill_markdown_tests {
    use super::{check_name, split_front_matter};

    /// A skill pasted as a whole `SKILL.md` carries its own identity, and the body
    /// the agent reads is the markdown under the front matter.
    #[test]
    fn a_pasted_skill_md_gives_up_its_name_and_description() {
        let (name, description, body) = split_front_matter(
            "",
            "",
            "---\nname: house-style\ndescription: how we write here\n---\n\n# House Style\n\nUse sentences.\n",
        );
        assert_eq!(name, "house-style");
        assert_eq!(description, "how we write here");
        assert_eq!(body, "# House Style\n\nUse sentences.");
    }

    /// The editor's fields are the source when there is no front matter, and a
    /// paragraph that merely starts with dashes is body text.
    #[test]
    fn a_body_without_front_matter_keeps_what_the_editor_says() {
        let (name, description, body) = split_front_matter(
            "house-style",
            "how we write",
            "# House Style\n\nUse sentences.",
        );
        assert_eq!(name, "house-style");
        assert_eq!(description, "how we write");
        assert_eq!(body, "# House Style\n\nUse sentences.");

        let (_, _, body) = split_front_matter("x", "y", "--- not a block\nstill body");
        assert_eq!(body, "--- not a block\nstill body");
    }

    /// The name is a directory in the checkout, so spaces become hyphens and case
    /// folds; anything that cannot be a path is refused rather than slugified into
    /// something surprising.
    #[test]
    fn a_name_is_a_directory() {
        assert_eq!(check_name(" House Style \n").expect("name"), "house-style");
        assert!(check_name("sql/notes").is_err());
        assert!(check_name("  ").is_err());
    }

    /// Two agents that cannot settle a finding must reach a person: the
    /// contract says to ask, and not to hide missing work behind `done`.
    #[test]
    fn the_run_contract_asks_instead_of_repeating_or_hiding() {
        let contract = super::CONTRACT.to_lowercase();
        let (_, section) = contract
            .split_once("## when you cannot settle it")
            .expect("a section for what cannot be settled");
        let section = section.split("\n## ").next().unwrap();
        assert!(section.contains("previous review"), "names the repeat");
        assert!(section.contains("still open"), "names the open finding");
        assert!(
            section.contains("cannot") && section.contains("will not"),
            "the other agent cannot or will not resolve it"
        );
        assert!(section.contains("ask_question"), "asks with the tool");
        assert!(
            section.contains("part of the task") && section.contains("done"),
            "partial work is not a done handover"
        );
    }

    /// The run contract is where an agent learns about the plan: where to write
    /// it, that the input carries it, and that departing from it is a question.
    #[test]
    fn the_run_contract_describes_the_plan() {
        let contract = super::CONTRACT;
        let (_, section) = contract.split_once("## The plan").expect("a plan section");
        let section = section.split("\n## ").next().unwrap();
        assert!(section.contains("plan.md"), "names plan.md");
        assert!(
            section.contains("$HULAHOOP_ARTIFACT_DIR"),
            "says where it goes"
        );
        assert!(section.contains("binding"), "says the plan is binding");
        assert!(
            section.contains("ask_question") && section.contains("deviate"),
            "a deviation is asked as a question"
        );
        let (_, input) = contract
            .split_once("The `plan` section")
            .expect("the input bullet");
        let input = input.split("\n- ").next().unwrap();
        assert!(input.contains("binding"));
        assert!(
            !input.contains("folded"),
            "nothing folds a comment into the plan"
        );
        assert!(
            input.contains("`plan.md`"),
            "a correction goes back into plan.md"
        );
    }

    /// The contract says what may send work back and how a later review runs.
    #[test]
    fn the_contract_defines_blocking_findings_and_later_rounds() {
        let contract = super::CONTRACT;
        assert!(contract.contains("`previous_review`"), "input is described");
        let (_, section) = contract
            .split_once("# Reviewing")
            .expect("a Reviewing section");
        for phrase in [
            "Done when",
            "house check",
            "defect in the changed code",
            "Follow-ups",
            "never changes the verdict",
            "fixed or still open",
            "rework itself introduced",
            "break the task's goal",
        ] {
            assert!(section.contains(phrase), "Reviewing lacks: {phrase}");
        }
    }
}

#[cfg(test)]
mod starter_tests {
    use super::{CONTRACT, HOUSE_RULES, HOUSE_RULES_NAME};
    use crate::db::Db;
    use crate::engine::Engine;
    use crate::model::Skill;
    use uuid::Uuid;

    struct World {
        engine: Engine,
        directory: std::path::PathBuf,
        workspace: Uuid,
    }

    impl Drop for World {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.directory);
        }
    }

    async fn world() -> World {
        let directory = std::env::temp_dir().join(format!("hulahoop-starter-{}", Uuid::now_v7()));
        let db = Db::open(&directory).await.unwrap();
        let workspace = db.seed_local().await.unwrap();
        World {
            engine: Engine::new(db),
            directory,
            workspace,
        }
    }

    impl World {
        async fn agent(&self, name: &str) -> crate::model::Agent {
            let id = Uuid::now_v7();
            let now = crate::db::now_rfc3339();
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
            self.engine
                .skills(self.workspace)
                .await
                .unwrap()
                .into_iter()
                .find(|skill| skill.name == HOUSE_RULES_NAME)
        }

        async fn carries(&self, agent: Uuid) -> Vec<String> {
            let skills = self.engine.agent_skills(agent).await.unwrap();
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
        assert!(HOUSE_RULES.contains("just test"));
        assert!(HOUSE_RULES.contains("only judges"));
        assert!(HOUSE_RULES.contains("does not run the whole suite"));
        assert!(HOUSE_RULES.contains("flake.nix"));
    }

    /// A workspace starts with the house rules on every agent: a skill like
    /// any other, offered by a description that says every turn reads it.
    #[tokio::test]
    async fn a_workspace_starts_with_house_rules_every_agent_reads() {
        let world = world().await;
        let developer = world.agent("Developer").await;
        let reviewer = world.agent("Reviewer").await;
        world
            .engine
            .seed_starter_skills(world.workspace, None)
            .await
            .unwrap();

        let rules = world.rules().await.expect("the starter skill");
        assert_eq!(rules.builtin, 0);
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
            .compose_prompt(&reviewer, true, &[], "")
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
            .compose_prompt(&agent, true, &[], "")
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
        world
            .engine
            .seed_starter_skills(world.workspace, None)
            .await
            .unwrap();
        let rules = world.rules().await.unwrap();

        world
            .engine
            .update_skill(rules.id, None, None, Some("Ship on Fridays."))
            .await
            .unwrap();
        world
            .engine
            .set_agent_skills(reviewer.id, &[])
            .await
            .unwrap();
        world
            .engine
            .seed_starter_skills(world.workspace, None)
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
        world
            .engine
            .seed_starter_skills(world.workspace, Some(architect.id))
            .await
            .unwrap();
        assert_eq!(world.carries(architect.id).await, vec![HOUSE_RULES_NAME]);
        assert!(world.carries(reviewer.id).await.is_empty());

        // ...and a workspace that deleted them does not get them back.
        assert!(world.engine.delete_skill(rules.id).await.unwrap());
        let tester = world.agent("Test Author").await;
        world
            .engine
            .seed_starter_skills(world.workspace, Some(tester.id))
            .await
            .unwrap();
        world
            .engine
            .seed_starter_skills(world.workspace, None)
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
        let now = crate::db::now_rfc3339();
        sqlx::query("insert into skills (id, workspace_id, name, description, source, builtin, created_at, updated_at) values (?,?, 'run-contract', 'old', '# Run contract', 1, ?, ?)")
            .bind(old).bind(world.workspace).bind(&now).bind(&now)
            .execute(&world.engine.db.pool).await.unwrap();
        sqlx::query("insert into agent_skills (agent_id, skill_id) values (?, ?)")
            .bind(developer.id)
            .bind(old)
            .execute(&world.engine.db.pool)
            .await
            .unwrap();

        world
            .engine
            .seed_starter_skills(world.workspace, None)
            .await
            .unwrap();
        let skills = world.engine.skills(world.workspace).await.unwrap();
        assert_eq!(skills.len(), 1);
        let rules = &skills[0];
        assert_eq!((rules.id, rules.name.as_str()), (old, HOUSE_RULES_NAME));
        assert_eq!(rules.builtin, 0);
        assert!(rules.source.contains("only judges"));
        assert_eq!(world.carries(developer.id).await, vec![HOUSE_RULES_NAME]);
        assert!(world.carries(reviewer.id).await.is_empty());
        // And it is now editable like any other.
        world
            .engine
            .update_skill(old, None, None, Some("Ours."))
            .await
            .unwrap();
        assert_eq!(world.rules().await.unwrap().source, "Ours.");
    }

    /// A workspace that already wrote a skill called house-rules keeps it; the
    /// old contract row just goes.
    #[tokio::test]
    async fn a_workspaces_own_house_rules_are_kept() {
        let world = world().await;
        let developer = world.agent("Developer").await;
        let own = world
            .engine
            .create_skill(world.workspace, "house-rules", "ours", "Never on Fridays.")
            .await
            .unwrap();
        let old = Uuid::now_v7();
        let now = crate::db::now_rfc3339();
        sqlx::query("insert into skills (id, workspace_id, name, description, source, builtin, created_at, updated_at) values (?,?, 'run-contract', 'old', '# Run contract', 1, ?, ?)")
            .bind(old).bind(world.workspace).bind(&now).bind(&now)
            .execute(&world.engine.db.pool).await.unwrap();
        sqlx::query("insert into agent_skills (agent_id, skill_id) values (?, ?)")
            .bind(developer.id)
            .bind(old)
            .execute(&world.engine.db.pool)
            .await
            .unwrap();
        world
            .engine
            .seed_starter_skills(world.workspace, None)
            .await
            .unwrap();
        let skills = world.engine.skills(world.workspace).await.unwrap();
        assert_eq!(skills.len(), 1);
        assert_eq!(
            (skills[0].id, skills[0].source.as_str()),
            (own.id, "Never on Fridays.")
        );
        assert!(world.carries(developer.id).await.is_empty());
    }

    /// v0.0.49 and older ask for `builtin` on every skill when they load a
    /// workspace. Dropping the field locked those apps out at sign-in.
    #[tokio::test]
    async fn an_app_released_before_this_can_still_read_skills() {
        let world = world().await;
        let db = &world.engine.db;
        let schema = crate::gql::build_schema(std::sync::Arc::new(Engine::new(Db {
            pool: db.pool.clone(),
            data_dir: db.data_dir.clone(),
            changes: db.changes.clone(),
        })));
        let asked = schema
            .execute(r#"{ __type(name: "Skill") { fields(includeDeprecated: true) { name } } }"#)
            .await;
        assert!(asked.errors.is_empty(), "{:?}", asked.errors);
        let fields = asked.data.into_json().unwrap().to_string();
        for field in [
            "id",
            "name",
            "description",
            "source",
            "builtin",
            "updatedAt",
        ] {
            assert!(fields.contains(&format!("\"name\":\"{field}\"")), "{field}");
        }
    }
}

#[cfg(test)]
mod pull_request_contract_tests {
    /// A rework turn is told the `pull_request` section exists and that fixing
    /// what it lists is part of the rework.
    #[test]
    fn the_run_contract_names_the_pull_request_section() {
        let contract = super::CONTRACT;
        assert!(
            contract.contains("pull_request"),
            "the section is not named"
        );
        let lower = contract.to_lowercase();
        assert!(
            lower.contains("review comment"),
            "review comments are not mentioned"
        );
        assert!(lower.contains("check"), "failing checks are not mentioned");
        assert!(lower.contains("rework"), "the rework duty is not stated");
    }
}

/// A run ends its turn through Hulahoop's tools. The texts sent in every
/// prompt name the tools and none of the text markers, which nothing reads any
/// more.
#[cfg(test)]
mod tools_contract_tests {
    use super::{CONTRACT, NO_REPOSITORY, TOOLS_SKILL};

    const MARKERS: [&str; 4] = [
        "HULAHOOP_VERDICT",
        "HULAHOOP_QUESTION",
        "HULAHOOP_COMMIT",
        "HULAHOOP_MEMORY",
    ];

    #[test]
    fn the_run_contract_ends_a_turn_through_the_tools() {
        for tool in ["record_verdict", "ask_question", "name_commit", "save_note"] {
            assert!(CONTRACT.contains(tool), "the contract does not name {tool}");
        }
        for marker in MARKERS {
            assert!(
                !CONTRACT.contains(marker),
                "the contract still names {marker}"
            );
        }
        let lower = CONTRACT.to_lowercase();
        for phrase in ["verdict line", "question line", "read by a program"] {
            assert!(
                !lower.contains(phrase),
                "the contract still says {phrase:?}"
            );
        }
        // Where the tools come from, and what to do without them.
        assert!(
            CONTRACT.contains("`hulahoop`"),
            "names the MCP server and skill"
        );
        assert!(
            lower.contains("only from tool calls"),
            "says turn results are read only from tool calls"
        );
    }

    #[test]
    fn the_no_repository_text_ends_through_the_tools() {
        for marker in MARKERS {
            assert!(
                !NO_REPOSITORY.contains(marker),
                "NO_REPOSITORY names {marker}"
            );
        }
        assert!(
            NO_REPOSITORY.contains("End the turn through the tools"),
            "NO_REPOSITORY does not say how the turn ends: {NO_REPOSITORY}"
        );
    }

    /// The skill is a word-for-word copy of `skills/hulahoop/SKILL.md` in
    /// `theskilllab/hulahoop-extensions` at commit
    /// 4ee54215bff71e8d86893e8a93df4cc58fa09f9b. A change upstream is copied
    /// here byte for byte, and this hash with it.
    #[test]
    fn the_tools_skill_is_the_upstream_copy() {
        assert_eq!(
            crate::db::sha256_hex(TOOLS_SKILL.as_bytes()),
            "8f3c82cccad8ac36805f703c79a10c3f5bdb4decc88535ac94d714dd318553e7"
        );
        assert_eq!(TOOLS_SKILL.len(), 2404);
        assert!(TOOLS_SKILL.starts_with("---\nname: hulahoop\n"));
    }
}

#[cfg(test)]
mod project_repos_contract_tests {
    /// The contract with its line breaks folded, so a phrase can be found
    /// wherever the markdown wraps it.
    fn folded() -> String {
        super::CONTRACT
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// A run is told what `project_repos` lists, that each path is a read-only
    /// reference copy at the base, and that changes go only in its checkout.
    #[test]
    fn the_run_contract_explains_project_repos_and_reference_copies() {
        let contract = folded();
        assert!(
            contract.contains("project_repos"),
            "the section is not named"
        );
        assert!(
            contract.contains("reference copy"),
            "reference copies are not explained"
        );
        assert!(
            contract.contains("Changes go only in your own checkout"),
            "the contract does not say where changes go"
        );
        assert!(
            contract.contains("A reference copy is the base, not another task's work in progress"),
            "the contract does not say a reference copy is the base"
        );
        assert!(
            contract.contains("A `path` that does not exist could not be prepared"),
            "the contract does not say what a missing path means"
        );
    }

    /// The bullet sits under "What you were given", right after `project_files`.
    #[test]
    fn project_repos_is_listed_after_project_files_in_what_you_were_given() {
        let contract = super::CONTRACT;
        let given = contract
            .find("## What you were given")
            .expect("the contract has no \"What you were given\" section");
        let rest = &contract[given + 2..];
        let section = &rest[..rest.find("\n## ").unwrap_or(rest.len())];
        let files = section
            .find("- `project_files`")
            .expect("project_files is not a bullet of the section");
        let repos = section
            .find("- `project_repos`")
            .expect("project_repos is not a bullet of the section");
        assert!(repos > files, "project_repos comes before project_files");
    }
}

//! Skills: knowledge written once and attached to the agents that need it.

use uuid::Uuid;

use crate::db;
use crate::engine::Engine;
use crate::model::{Agent, Repo};
use crate::repo_choice;
use crate::services::SkillService;
use hulahoop_core::runspec::SkillInput;

/// The contract every turn has to read: what the server hands over, the
/// tools a turn ends through, and how a turn ends. It is the server's own text and part
/// of every prompt; it is not a skill, and nobody attaches or edits it.
pub const CONTRACT: &str = include_str!("../skills/run-contract.md");
/// What the contract was called while it was stored as a built-in skill.
pub(crate) const OLD_CONTRACT_SKILL: &str = "run-contract";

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
repository, choose that one. An unknown name is refused with the valid names. \
Otherwise work it out: read the task, the descriptions above and the code in the \
reference copies, and find where the files this task would change live. A project \
has few repositories, so this nearly always settles it. Choose the best fit and \
say why in the reason, even when you are not certain: a person reads the reason \
and can move the task. Call `ask_question`, naming the repositories, only when \
the work plainly belongs in none of them, or when you have read the code and two \
fit equally and the choice changes what gets built. Do not ask before you have \
looked. The choice takes effect when your turn \
ends with a verdict; every later turn gets a checkout there. A turn that ends \
with a verdict and no choice leaves the task blocked for a person. If the work \
needs changes in more than one repository, choose the one this task works in and \
list the others in `others`, each with its part of the plan and whether it merges \
`before` or `after` this task. Hulahoop files a backlog task for each, and a \
person starts it. A task never changes two repositories, and there is no text \
marker for this.";

impl Engine {
    /// The skills that have to be written into a checkout before a run.
    pub async fn skill_inputs(&self, agent_id: Uuid) -> anyhow::Result<Vec<SkillInput>> {
        Ok(SkillService::new(&self.db)
            .of_agent(agent_id)
            .await?
            .into_iter()
            .map(|skill| SkillInput {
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
    /// empty when there is none. `onboarding` is the run's repository's
    /// onboarding note, given in its own section; empty when there is none.
    pub async fn compose_prompt(
        &self,
        agent: &Agent,
        has_repo: bool,
        choose_from: &[Repo],
        memory_index: &str,
        onboarding: &str,
    ) -> anyhow::Result<String> {
        let skills = SkillService::new(&self.db).of_agent(agent.id).await?;
        let mut prompt = String::new();
        prompt.push_str(CONTRACT.trim());
        prompt.push_str("\n\n");
        if !choose_from.is_empty() {
            prompt.push_str(&format!(
                "{CHOOSE_REPOSITORY}\n\n{}\n\n{CHOOSE_REPOSITORY_HOW}\n\n",
                repo_choice::repository_lines(choose_from)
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
        let onboarding = onboarding.trim();
        if !onboarding.is_empty() {
            prompt.push_str("\n# How to work in this repository\n\n");
            prompt.push_str(onboarding);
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

    /// Prompt provenance: the hash now covers the role prompt and everything the
    /// agent was told, so two runs with different instructions never share a id.
    pub fn prompt_revision(&self, prompt: &str) -> String {
        db::sha256_hex(prompt.as_bytes())
    }
}

#[cfg(test)]
mod tests;

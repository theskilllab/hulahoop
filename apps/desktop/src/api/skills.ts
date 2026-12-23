import { gql } from "./core";

export interface Skill {
  id: string;
  name: string;
  description: string;
  source: string;
  /** Read in full at the start of every turn, instead of being offered by its
   *  description and opened when the work calls for it. */
  updatedAt: string;
}

export const SKILL_FIELDS = `id name description source updatedAt`;

export async function loadSkills(workspaceId: string): Promise<Skill[]> {
  const data = await gql<{ skills: Skill[] }>(
    `query ($w: UUID!) { skills(workspaceId: $w) { ${SKILL_FIELDS} } }`,
    { w: workspaceId },
  );
  return data.skills;
}

export async function createSkill(
  workspaceId: string,
  name: string,
  description: string,
  source: string,
): Promise<Skill> {
  const data = await gql<{ createSkill: Skill }>(
    `mutation ($w: UUID!, $n: String!, $d: String, $s: String!) {
      createSkill(workspaceId: $w, name: $n, description: $d, source: $s) { ${SKILL_FIELDS} }
    }`,
    { w: workspaceId, n: name, d: description, s: source },
  );
  return data.createSkill;
}

export async function updateSkill(
  id: string,
  changes: { name?: string; description?: string; source?: string },
): Promise<Skill> {
  const data = await gql<{ updateSkill: Skill }>(
    `mutation ($id: UUID!, $n: String, $d: String, $s: String) {
      updateSkill(id: $id, name: $n, description: $d, source: $s) { ${SKILL_FIELDS} }
    }`,
    {
      id,
      n: changes.name ?? null,
      d: changes.description ?? null,
      s: changes.source ?? null,
    },
  );
  return data.updateSkill;
}

export async function deleteSkill(id: string): Promise<boolean> {
  const data = await gql<{ deleteSkill: boolean }>(
    `mutation ($id: UUID!) { deleteSkill(id: $id) }`,
    { id },
  );
  return data.deleteSkill;
}

/** Which agents carry which skills. The library shows this before it lets you
 *  write another skill for something already loaded. */
export async function loadSkillUsage(workspaceId: string): Promise<Record<string, string[]>> {
  const data = await gql<{ skillUsage: { skillId: string; agentNames: string[] }[] }>(
    `query ($w: UUID!) { skillUsage(workspaceId: $w) { skillId agentNames } }`,
    { w: workspaceId },
  );
  return Object.fromEntries(data.skillUsage.map((row) => [row.skillId, row.agentNames]));
}

/** The workspace's agents with the skills each one carries, for the Used-by
 *  toggles on the Skills page. */
export async function loadAgentSkills(
  workspaceId: string,
): Promise<{ id: string; name: string; skills: Skill[] }[]> {
  const data = await gql<{ agents: { id: string; name: string; skills: Skill[] }[] }>(
    `query ($w: UUID!) { agents(workspaceId: $w) { id name skills { id } } }`,
    { w: workspaceId },
  );
  return data.agents;
}

export async function setAgentSkills(agentId: string, skillIds: string[]): Promise<Skill[]> {
  const data = await gql<{ setAgentSkills: Skill[] }>(
    `mutation ($a: UUID!, $s: [UUID!]!) { setAgentSkills(agentId: $a, skillIds: $s) { ${SKILL_FIELDS} } }`,
    { a: agentId, s: skillIds },
  );
  return data.setAgentSkills;
}

export async function setAgentInstructions(agentId: string, agentsMd: string): Promise<boolean> {
  const data = await gql<{ setAgentInstructions: boolean }>(
    `mutation ($a: UUID!, $m: String!) { setAgentInstructions(agentId: $a, agentsMd: $m) }`,
    { a: agentId, m: agentsMd },
  );
  return data.setAgentInstructions;
}

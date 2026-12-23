/* eslint-disable max-lines -- longer than the limit when it was set; split it */
import type { ToolFolder } from "./toolFolders";
import type { LumiAction, LumiSkipped } from "./lumiApi";
import type { CreatedRoutine } from "./routineApi";
import { connect, forgetRemoteServer, gql, normalizeServer, probe, saveRemote } from "./api/core";
import { LUMI_ACTION_FIELDS } from "./api/tasks";
import type { IssueStatus } from "./api/tasks";

export {
  invoke,
  WORKSPACE_KEY,
  savedRemote,
  saveRemote,
  forgetRemoteServer,
  connect,
  normalizeServer,
  probe,
  GqlError,
  gql,
} from "./api/core";
export type { Connection } from "./api/core";
export { loadRunnerCapacity, fmtGb, loadTranscript, loadRecentRuns, loadAgentActivity } from "./api/runs";
export type {
  RunDecision,
  Run,
  TranscriptEntry,
  TranscriptPage,
  Review,
  RunnerCapacity,
  RecentRun,
  ActivityLine,
  AgentActivity,
} from "./api/runs";
export {
  ISSUE_SUMMARY_FIELDS,
  LUMI_ACTION_FIELDS,
  ISSUE_DETAIL_FIELDS,
  loadBoard,
  loadDoneIssueCount,
  IssueGoneError,
  loadIssueDetail,
  createIssue,
  updateIssue,
  moveIssue,
  setIssueReady,
  addComment,
  loadWorkspaceIssues,
} from "./api/tasks";
export type {
  IssueStatus,
  Comment,
  Mention,
  Assignee,
  IssueStats,
  StuckReason,
  Issue,
  IssueSummary,
  SubTaskSummary,
  CreateIssueInput,
} from "./api/tasks";

export interface Repo {
  id: string;
  name: string;
  /** The url Hulahoop clones the repository from into its own mirror. */
  remoteUrl: string | null;
  vcs: string;
  baseBookmark: string;
  contractVersion: string;
  fetchedAt: string | null;
  /** One line that tells agents what the repository is for; null until seeded or written. */
  description: string | null;
  /** Folders on the runner's machine its runs may read, once approved; absent where not loaded. */
  toolFolders?: ToolFolder[];
  /** Why the server would refuse to unlink it, in its own words; null when it would not; absent where not loaded. */
  unlinkRefusal?: string | null;
  /** Whether its base had no files at the last fetch; absent where not loaded. */
  baseEmpty?: boolean;
  /** `owner/name` when it is on GitHub; absent where not loaded. */
  fullName?: string | null;
  /** Why its newest finished fetch failed; null when it did not; absent where not loaded. */
  fetchProblem?: string | null;
}

export interface Agent {
  /** Which connector this agent signs in with, where its harness offers two. */
  connector: string | null;
  id: string;
  name: string;
  adapter: string;
  model: string;
  agentsMd: string;
  skills: Skill[];
}

/** A model a harness offers, with the price a cost estimate needs. */
export interface ModelOption {
  id: string;
  label: string;
  provider: string;
  costIn: number | null;
  costOut: number | null;
  contextWindow: number | null;
}

export interface Project {
  id: string;
  name: string;
  /** `BAL` in `BAL-15`. Null until somebody decides one. */
  prefix: string | null;
  /** One of the eight palette colours, as `#rrggbb`. */
  color: string;
  repos: Repo[];
}

export interface Workspace {
  id: string;
  name: string;
  slug: string;
  /** What an issue with no project is called by. */
  defaultPrefix: string;
  /** The harness and model Lumi answers with. Null until somebody picks one. */
  lumiHarness: string | null;
  lumiModel: string | null;
  /** The IANA zone the workspace's routines keep time in; null when never set, which reads as UTC. */
  timeZone: string | null;
}

/** A task Lumi read while answering. */
export interface LumiSource {
  issueId: string;
  key: string;
  title: string;
}

/** An artifact Lumi read while answering. */
export interface LumiArtifactSource {
  artifactId: string;
  title: string;
  attachedTo: string;
}

/** One turn of the Lumi conversation. A `lumi` row lists what Lumi did while answering. */
export interface LumiMessage {
  id: string;
  role: "user" | "lumi";
  body: string;
  context: string | null;
  createdAt: string;
  /** Who asked; null on Lumi's rows and on questions older than the field. */
  askedBy: string | null;
  /** On a question Lumi is still answering: the task it last read. Null otherwise. */
  reading: LumiSource | null;
  /** On an answer: the tasks Lumi read for it, first read first, at most 8. */
  sources: LumiSource[];
  /** On an answer: the artifacts Lumi read for it, first read first, at most 8. */
  artifactSources: LumiArtifactSource[];
  /** On an answer: the changes Lumi made or tried, in order. */
  actions: LumiAction[];
  /** On an answer: quick replies the person can pick as the next question. */
  chips: string[];
  /** On an answer: what Lumi chose not to do, and why. */
  skipped: LumiSkipped[];
  /** On a routine's report: the routine. Null on every other message. */
  routineId: string | null;
  /** On a routine's report: its title, "Daily recap · 11 Dec". */
  title: string | null;
  /** On a reply: the routines its job created, deleted ones too. */
  createdRoutines: CreatedRoutine[];
}

export type WorkflowSection = {
  status: IssueStatus;
  title: string;
  owner: string;
  agent: string | null;
  /// The `Users:` line as written: `human`, `@Implementer`, `any`.
  users: string[];
  agents: string[];
  anyAgent: boolean;
  next: IssueStatus | null;
  nexts: IssueStatus[];
  /// Each move with its own reason: what the arrows and the table print.
  transitions: { to: IssueStatus; title: string; when: string | null }[];
  /// The sentence the arrow shows and the transitions table prints.
  when: string | null;
  body: string;
};

export type WorkflowDoc = {
  source: string;
  updatedAt: string | null;
  sections: WorkflowSection[];
  errors: string[];
};

export interface Skill {
  id: string;
  name: string;
  description: string;
  source: string;
  /** Read in full at the start of every turn, instead of being offered by its
   *  description and opened when the work calls for it. */
  updatedAt: string;
}

export interface Milestone {
  id: string;
  projectId: string | null;
  title: string;
  body: string;
  status: string;
  targetDate: string | null;
  createdAt: string;
}

export interface Artifact {
  id: string;
  projectId: string | null;
  milestoneId: string | null;
  /** The task this artifact belongs to, when it belongs to one. */
  issueId: string | null;
  title: string;
  createdAt: string;
  /** Plan, spec, report, notes or a plain file. */
  type: "plan" | "spec" | "report" | "notes" | "file";
  /** Markdown body; empty for a plain file. */
  content: string;
  files: ArtifactFile[];
  /** Person or agent who wrote it. */
  author: string;
  authorIsAgent: boolean;
  updatedAt: string;
}

export interface ArtifactFile {
  id: string;
  filename: string;
  mime: string;
  size: number;
}

export async function deleteArtifact(id: string): Promise<boolean> {
  const data = await gql<{ deleteArtifact: boolean }>(`mutation ($id: UUID!) { deleteArtifact(id: $id) }`, { id });
  return data.deleteArtifact;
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

export const MILESTONE_FIELDS = `id projectId title body status targetDate createdAt`;

export interface CostTotals {
  runs: number;
  succeeded: number;
  failed: number;
  cancelled: number;
  tokensIn: number;
  tokensOut: number;
  cacheRead: number;
  cacheWrite: number;
  knownCostRuns: number;
  equivalentUsd: number;
  knownCashRuns: number;
  cashUsd: number;
  activeRuns: number;
  activeMinutes: number;
  knownTurnRuns: number;
  turns: number;
  knownToolRuns: number;
  tools: number;
}

/** The runs behind tasks merged in the period, narrowed to the chosen agent and model. */
export interface CostCohort {
  tasks: number;
  runs: number;
  failedRuns: number;
  succeededRuns: number;
  tokensIn: number;
  tokensOut: number;
  activeRuns: number;
  activeMinutes: number;
  knownCostRuns: number;
  equivalentUsd: number;
  knownTurnRuns: number;
  turns: number;
  knownToolRuns: number;
  tools: number;
}

export interface CostReport {
  period: "today" | "3d" | "7d" | "30d" | "mtd";
  start: string;
  end: string;
  priorStart: string;
  current: CostTotals;
  previous: CostTotals;
  tasks: CostCohort;
  priorTasks: CostCohort;
  /** The same cohort, one row per model. */
  modelTasks: (CostCohort & { label: string })[];
  /** Every agent and model that have run together, for narrowing the filters. */
  pairs: { agentId: string; model: string }[];
  month: CostTotals;
  planUsage: (CostTotals & { label: string })[];
  monthElapsedDays: number;
  monthTotalDays: number;
  unsuccessfulTasks: number;
  daily: (CostTotals & { label: string })[];
  dailyModels: (CostTotals & { day: string; model: string })[];
  agents: (CostTotals & { label: string })[];
  models: (CostTotals & { label: string })[];
  failureReasons: (CostTotals & { label: string })[];
  failures: { id: string; issueId: string; issueKey: string; issueTitle: string;
    agent: string; model: string; reason: string; finishedAt: string; apiEquivalentUsd: number | null }[];
  settings: { apiBudgetUsd: number | null; successTargetPercent: number | null };
  plans: { connectorId: string; label: string; monthlyFeeUsd: number; allowanceTokens: number | null }[];
}

export async function loadCostReport(workspaceId: string, period: CostReport["period"], agentId: string | null, model: string | null): Promise<CostReport> {
  const data = await gql<{ costReport: CostReport }>(
    `query ($w: UUID!, $p: String!, $a: UUID, $m: String) {
      costReport(workspaceId: $w, period: $p, agentId: $a, model: $m)
    }`,
    { w: workspaceId, p: period, a: agentId, m: model },
  );
  return data.costReport;
}

export async function saveCostSettings(workspaceId: string, budget: number | null, target: number | null): Promise<void> {
  await gql(`mutation ($w: UUID!, $b: Float, $t: Float) {
    saveCostSettings(workspaceId: $w, apiBudgetUsd: $b, successTargetPercent: $t)
  }`, { w: workspaceId, b: budget, t: target });
}

export async function saveCostPlan(workspaceId: string, connector: string, label: string, fee: number, allowance: number | null): Promise<void> {
  await gql(`mutation ($w: UUID!, $c: String!, $l: String!, $f: Float!, $a: Int) {
    saveCostPlan(workspaceId: $w, connectorId: $c, label: $l, monthlyFeeUsd: $f, allowanceTokens: $a)
  }`, { w: workspaceId, c: connector, l: label, f: fee, a: allowance });
}

const WORKFLOW_FIELDS = `source updatedAt errors
      sections { status title owner agent users agents anyAgent next nexts when body
        transitions { to title when } }`;

export async function loadWorkflow(workspaceId: string): Promise<WorkflowDoc> {
  const data = await gql<{ workflow: WorkflowDoc }>(
    `query ($w: UUID!) { workflow(workspaceId: $w) { ${WORKFLOW_FIELDS} } }`,
    { w: workspaceId },
  );
  return data.workflow;
}

export async function saveWorkflow(workspaceId: string, source: string): Promise<WorkflowDoc> {
  const data = await gql<{ setWorkflow: WorkflowDoc }>(
    `mutation ($w: UUID!, $s: String!) { setWorkflow(workspaceId: $w, source: $s) { ${WORKFLOW_FIELDS} } }`,
    { w: workspaceId, s: source },
  );
  return data.setWorkflow;
}

export async function loadMilestones(workspaceId: string): Promise<Milestone[]> {
  const data = await gql<{ milestones: Milestone[] }>(
    `query ($workspaceId: UUID!) { milestones(workspaceId: $workspaceId) { ${MILESTONE_FIELDS} } }`,
    { workspaceId },
  );
  return data.milestones;
}

export const ARTIFACT_FIELDS = `id projectId milestoneId issueId title type content author authorIsAgent createdAt updatedAt files { id filename mime size }`;

export async function loadArtifacts(workspaceId: string): Promise<Artifact[]> {
  const data = await gql<{ artifacts: Artifact[] }>(
    `query ($workspaceId: UUID!) { artifacts(workspaceId: $workspaceId) { ${ARTIFACT_FIELDS} } }`,
    { workspaceId },
  );
  return data.artifacts;
}

/** Upload a file: base64 in the mutation body, bytes on the server's disk. */
export async function uploadArtifact(input: {
  workspaceId: string;
  projectId: string | null;
  milestoneId: string | null;
  issueId?: string | null;
  title: string;
  file: File;
}): Promise<Artifact> {
  const buffer = new Uint8Array(await input.file.arrayBuffer());
  let binary = "";
  const chunk = 0x8000;
  for (let index = 0; index < buffer.length; index += chunk) {
    binary += String.fromCharCode(...buffer.subarray(index, index + chunk));
  }
  const data = await gql<{ createArtifact: Artifact }>(
    `mutation ($workspaceId: UUID!, $projectId: UUID, $milestoneId: UUID, $issueId: UUID, $title: String, $filename: String!, $mime: String, $contentBase64: String!) {
      createArtifact(workspaceId: $workspaceId, projectId: $projectId, milestoneId: $milestoneId, issueId: $issueId, title: $title, filename: $filename, mime: $mime, contentBase64: $contentBase64) { ${ARTIFACT_FIELDS} }
    }`,
    {
      workspaceId: input.workspaceId,
      projectId: input.projectId,
      milestoneId: input.milestoneId,
      issueId: input.issueId ?? null,
      title: input.title,
      filename: input.file.name,
      mime: input.file.type || null,
      contentBase64: btoa(binary),
    },
  );
  return data.createArtifact;
}

async function toBase64(file: File): Promise<string> {
  const buffer = new Uint8Array(await file.arrayBuffer());
  let binary = "";
  for (let index = 0; index < buffer.length; index += 0x8000) {
    binary += String.fromCharCode(...buffer.subarray(index, index + 0x8000));
  }
  return btoa(binary);
}

/** Attach files to an artifact; returns the artifact as the server now holds it. */
export async function addArtifactFiles(artifactId: string, files: File[]): Promise<void> {
  for (const file of files) {
    await gql(
      `mutation ($artifactId: UUID!, $filename: String!, $mime: String, $contentBase64: String!) {
        addArtifactFile(artifactId: $artifactId, filename: $filename, mime: $mime, contentBase64: $contentBase64) { id }
      }`,
      { artifactId, filename: file.name, mime: file.type || null, contentBase64: await toBase64(file) },
    );
  }
}

/** The artifact was created but a file upload failed; it exists and can be opened to add the rest. */
export class PartialArtifactError extends Error {
  constructor(
    readonly artifact: Artifact,
    cause: unknown,
  ) {
    super(cause instanceof Error ? cause.message : String(cause));
  }
}

/** A document artifact owned by a task or a milestone, with any files dropped on it. */
export async function createArtifact(input: {
  workspaceId: string;
  title: string;
  type: Artifact["type"];
  content: string;
  issueId: string | null;
  milestoneId: string | null;
  files: File[];
}): Promise<Artifact> {
  const { files, ...fields } = input;
  const data = await gql<{ createArtifactDocument: Artifact }>(
    `mutation ($workspaceId: UUID!, $title: String!, $type: String!, $content: String, $issueId: UUID, $milestoneId: UUID) {
      createArtifactDocument(workspaceId: $workspaceId, title: $title, type: $type, content: $content, issueId: $issueId, milestoneId: $milestoneId) { ${ARTIFACT_FIELDS} }
    }`,
    fields,
  );
  try {
    await addArtifactFiles(data.createArtifactDocument.id, files);
  } catch (cause) {
    throw new PartialArtifactError(data.createArtifactDocument, cause);
  }
  return data.createArtifactDocument;
}

export async function updateArtifact(id: string, fields: { title?: string; type?: Artifact["type"]; content?: string }): Promise<void> {
  await gql(
    `mutation ($id: UUID!, $title: String, $type: String, $content: String) { updateArtifact(id: $id, title: $title, type: $type, content: $content) { id } }`,
    { id, ...fields },
  );
}

export async function moveArtifact(id: string, owner: { issueId: string | null; milestoneId: string | null }): Promise<void> {
  await gql(
    `mutation ($id: UUID!, $issueId: UUID, $milestoneId: UUID) { moveArtifact(id: $id, issueId: $issueId, milestoneId: $milestoneId) { id } }`,
    { id, ...owner },
  );
}

export async function removeArtifactFile(id: string): Promise<void> {
  await gql(`mutation ($id: UUID!) { removeArtifactFile(id: $id) }`, { id });
}

/** The file's bytes, fetched with the bearer token; previews read these too. */
export async function fetchArtifactBlob(artifact: Pick<ArtifactFile, "id" | "filename">): Promise<Blob> {
  const current = await connect();
  const response = await fetch(`${current.url}/artifacts/${artifact.id}`, {
    headers: { authorization: `Bearer ${current.token}` },
  });
  if (!response.ok) throw new Error(`the server answered ${response.status} for ${artifact.filename}`);
  return response.blob();
}

/** Fetch the bytes with the bearer token, then hand them to the browser to save. */
export async function downloadArtifact(artifact: Pick<ArtifactFile, "id" | "filename">): Promise<void> {
  const blob = await fetchArtifactBlob(artifact);
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = artifact.filename;
  link.click();
  URL.revokeObjectURL(url);
}

export interface WorkspaceSnapshot {
  workspaces: Workspace[];
  workspace: Workspace;
  projects: Project[];
  agents: Agent[];
}

/**
 * Workspaces are the top of the tree, and a server can hold more than one. The
 * chosen id is remembered, so a reload lands where the last one left off.
 */
export async function loadWorkspace(workspaceId?: string | null): Promise<WorkspaceSnapshot> {
  const data = await gql<{ workspaces: Workspace[] }>(
    `{ workspaces { id name slug defaultPrefix lumiHarness lumiModel timeZone } }`,
  );
  const workspace =
    data.workspaces.find((entry) => entry.id === workspaceId) ?? data.workspaces[0];
  if (!workspace) throw new Error("the server has no workspace yet");
  const projects = await gql<{ projects: Project[] }>(
    `query ($id: UUID!) { projects(workspaceId: $id) { id name prefix color repos { id name remoteUrl vcs baseBookmark contractVersion fetchedAt description unlinkRefusal baseEmpty fullName fetchProblem toolFolders { id path onPath why state askedBy issueKey decidedBy createdAt decidedAt } } } }`,
    { id: workspace.id },
  );
  const agents = await gql<{ agents: Agent[] }>(
    `query ($id: UUID!) { agents(workspaceId: $id) {
      id name adapter model agentsMd connector
      skills { ${SKILL_FIELDS} }
    } }`,
    { id: workspace.id },
  );
  return {
    workspaces: data.workspaces,
    workspace,
    projects: projects.projects,
    agents: agents.agents,
  };
}

export async function createWorkspace(name: string, prefix?: string): Promise<Workspace> {
  const data = await gql<{ createWorkspace: Workspace }>(
    `mutation ($name: String!, $prefix: String) { createWorkspace(name: $name, prefix: $prefix) { id name slug defaultPrefix } }`,
    { name, prefix: prefix?.trim() ? prefix.trim() : null },
  );
  return data.createWorkspace;
}

export async function updateWorkspace(
  id: string,
  name?: string,
  defaultPrefix?: string,
): Promise<Workspace> {
  const data = await gql<{ updateWorkspace: Workspace }>(
    `mutation ($id: UUID!, $name: String, $defaultPrefix: String) {
       updateWorkspace(id: $id, name: $name, defaultPrefix: $defaultPrefix) { id name slug defaultPrefix }
     }`,
    { id, name: name ?? null, defaultPrefix: defaultPrefix ?? null },
  );
  return data.updateWorkspace;
}

const LUMI_FIELDS = `id role body context createdAt askedBy reading { issueId key title } sources { issueId key title } artifactSources { artifactId title attachedTo } actions { ${LUMI_ACTION_FIELDS} } chips skipped { task { issueId key title } reason } routineId title createdRoutines { id name schedule at deleted }`;

export async function loadLumiMessages(workspaceId: string): Promise<LumiMessage[]> {
  const data = await gql<{ lumiMessages: LumiMessage[] }>(
    `query ($id: UUID!) { lumiMessages(workspaceId: $id) { ${LUMI_FIELDS} } }`,
    { id: workspaceId },
  );
  return data.lumiMessages;
}

/** The question lands at once; the answer arrives as its own message later. */
export async function askLumi(
  workspaceId: string,
  text: string,
  context?: string,
): Promise<LumiMessage> {
  const data = await gql<{ askLumi: LumiMessage }>(
    `mutation ($id: UUID!, $text: String!, $context: String) {
       askLumi(workspaceId: $id, text: $text, context: $context) { ${LUMI_FIELDS} }
     }`,
    { id: workspaceId, text, context: context ?? null },
  );
  return data.askLumi;
}

export async function setWorkspaceLumi(
  workspaceId: string,
  harness: string,
  model: string,
): Promise<Workspace> {
  const data = await gql<{ setWorkspaceLumi: Workspace }>(
    `mutation ($id: UUID!, $harness: String!, $model: String!) {
       setWorkspaceLumi(workspaceId: $id, harness: $harness, model: $model) {
         id name slug defaultPrefix lumiHarness lumiModel timeZone
       }
     }`,
    { id: workspaceId, harness, model },
  );
  return data.setWorkspaceLumi;
}

export interface NewRepo {
  name: string;
  remoteUrl: string;
  baseBookmark: string;
  /** "" leaves it to be seeded from GitHub or the README. */
  description: string;
}

/** The project, and the repositories it links, save together or not at all. */
export async function createProject(
  workspaceId: string,
  input: { name: string; prefix: string; color: string; repos: NewRepo[] },
): Promise<string> {
  const data = await gql<{ createProject: { id: string } }>(
    `mutation ($workspaceId: UUID!, $name: String!, $prefix: String!, $color: String!, $repos: [NewRepoInput!]) {
       createProject(workspaceId: $workspaceId, name: $name, prefix: $prefix, color: $color, repos: $repos) { id }
     }`,
    {
      workspaceId,
      ...input,
      repos: input.repos.map(({ name, remoteUrl, baseBookmark }) => ({ name, remoteUrl, baseBookmark })),
    },
  );
  return data.createProject.id;
}

export async function updateProject(id: string, name: string, color: string): Promise<void> {
  await gql(
    `mutation ($id: UUID!, $name: String!, $color: String!) { updateProject(id: $id, name: $name, color: $color) { id } }`,
    { id, name, color },
  );
}

export async function setProjectPrefix(projectId: string, prefix: string): Promise<void> {
  await gql(
    `mutation ($projectId: UUID!, $prefix: String!) { setProjectPrefix(projectId: $projectId, prefix: $prefix) { id } }`,
    { projectId, prefix },
  );
}

/// Take a repository off its project. The server refuses while open tasks use it or it has run history.
export async function unlinkRepo(id: string): Promise<void> {
  await gql(`mutation ($id: UUID!) { unlinkRepo(id: $id) { id } }`, { id });
}

export interface GithubRepo {
  fullName: string;
  name: string;
  owner: string;
  private: boolean;
  archived: boolean;
  defaultBranch: string;
  cloneUrl: string;
}

/// Every repository the installed GitHub app can reach. Reads the stored app key,
/// mints the app JWT on the server, and never exposes a token to the browser.
export async function loadGithubRepos(): Promise<GithubRepo[]> {
  const data = await gql<{ githubRepos: GithubRepo[] }>(
    `query { githubRepos { fullName name owner private archived defaultBranch cloneUrl } }`,
  );
  return data.githubRepos;
}

/// One permission Hulahoop needs from the GitHub app, against what an installation grants.
export interface GithubPermission {
  key: string;
  name: string;
  needed: string;
  granted: string | null;
  ok: boolean;
  serves: string;
}

/// One account or organisation the GitHub app is installed on.
export interface GithubInstallation {
  id: string;
  account: string;
  accountType: string;
  allRepositories: boolean;
  suspended: boolean;
  permissions: GithubPermission[];
}

/// Where the GitHub app is installed and which needed permissions each installation grants.
/// Read live from GitHub on every call, since grants change there without telling us.
export async function loadGithubInstallations(): Promise<GithubInstallation[]> {
  const data = await gql<{ githubInstallations: GithubInstallation[] }>(
    `query { githubInstallations { id account accountType allRepositories suspended permissions { key name needed granted ok serves } } }`,
  );
  return data.githubInstallations;
}

/// Link a repository by its url, with its base: the first fetch creates that
/// base in an empty repository. It has no checkout on this machine, so the
/// runner clones into a mirror it owns on the first run.
export async function addRepo(projectId: string, repo: NewRepo): Promise<string> {
  const data = await gql<{ addRepo: { id: string } }>(
    `mutation ($projectId: UUID!, $name: String!, $remoteUrl: String!, $baseBookmark: String) {
       addRepo(projectId: $projectId, name: $name, remoteUrl: $remoteUrl, baseBookmark: $baseBookmark) { id }
     }`,
    { projectId, name: repo.name, remoteUrl: repo.remoteUrl, baseBookmark: repo.baseBookmark },
  );
  return data.addRepo.id;
}


export async function setBaseBookmark(id: string, bookmark: string): Promise<void> {
  await gql(`mutation ($id: UUID!, $bookmark: String!) { updateRepo(id: $id, baseBookmark: $bookmark) { id } }`, {
    id,
    bookmark,
  });
}

export async function fetchRepo(id: string): Promise<void> {
  await gql(`mutation ($id: UUID!) { fetchRepo(id: $id) { id } }`, { id });
}

/** The harness's own catalogue; the server reads it from the harness, not from us. */
export async function loadModels(harness: string): Promise<ModelOption[]> {
  const data = await gql<{ models: ModelOption[] }>(
    `query ($h: String!) { models(harness: $h) { id label provider costIn costOut contextWindow } }`,
    { h: harness },
  );
  return data.models;
}

/** One thing a person connects. Two entries can share a provider: Claude Code
 *  accepts a plan login or a billed key, and they are separate purchases. */
export type ConnectorRow = {
  id: string;
  provider: string;
  kind: string;
  group: string;
  name: string;
  icon: string;
  desc: string;
  enables: string;
  connected: boolean;
  label: string | null;
  appId: string | null;
  connectedAt: string | null;
  /** The harness adapters this entry can sign in (`claude_code`, `pi`); empty outside Agent access. */
  harnesses: string[];
  /** The plans a person can say they are on. Names only: the fee lives in Cost control. */
  plans: ConnectorPlan[];
  /** The chosen plan's id, if any. */
  plan: string | null;
};

export interface ConnectorPlan {
  id: string;
  name: string;
}

export const CONNECTION_FIELDS = `
  id provider kind group name icon desc enables connected label appId connectedAt harnesses plan plans { id name }
`;

export async function loadConnections(): Promise<ConnectorRow[]> {
  const data = await gql<{ connections: ConnectorRow[] }>(
    `query { connections { ${CONNECTION_FIELDS} } }`,
  );
  return data.connections;
}

/** Says which plan a connected entry is on, or clears it with null. */
export async function setConnectorPlan(id: string, plan: string | null): Promise<ConnectorRow> {
  const data = await gql<{ setConnectorPlan: ConnectorRow }>(
    `mutation ($id: String!, $plan: String) { setConnectorPlan(id: $id, plan: $plan) { ${CONNECTION_FIELDS} } }`,
    { id, plan },
  );
  return data.setConnectorPlan;
}

/** One place the decision model can be served from. */
export interface DecisionSource {
  /** "opencode-go" or "openrouter". */
  id: string;
  name: string;
  /** Whether the key this source needs is stored. */
  connected: boolean;
  /** The model this source would ask; null when none was chosen yet. */
  model: string | null;
  models: { id: string; name: string }[];
}

/** Who serves the decision model, and what each source offers. */
export interface DecisionSetup {
  source: string;
  /** Whether a decision model is in use: the chosen source is connected. */
  active: boolean;
  sources: DecisionSource[];
}

const DECISION_SETUP_FIELDS = `source active sources { id name connected model models { id name } }`;

export async function loadDecisionSetup(): Promise<DecisionSetup> {
  const data = await gql<{ decisionSetup: DecisionSetup }>(`query { decisionSetup { ${DECISION_SETUP_FIELDS} } }`);
  return data.decisionSetup;
}

/** Chooses who serves the decision model and, optionally, which model. The server tests OpenCode Go first. */
export async function setDecisionSource(source: string, model: string | null = null): Promise<DecisionSetup> {
  const data = await gql<{ setDecisionSource: DecisionSetup }>(
    `mutation ($source: String!, $model: String) { setDecisionSource(source: $source, model: $model) { ${DECISION_SETUP_FIELDS} } }`,
    { source, model },
  );
  return data.setDecisionSource;
}

export type SignInState = "starting" | "waiting" | "done" | "failed" | "cancelled";

/** One OAuth sign-in the server drives through the harness's own login. */
export interface SignIn {
  id: string;
  connectorId: string;
  state: SignInState;
  /** The page to sign in on, once the login has printed it. */
  url: string | null;
  /** A device code to type on that page, when the provider uses one. */
  userCode: string | null;
  /** The provider shows a code after sign-in that has to be pasted back. */
  needsCode: boolean;
  error: string | null;
}

export const SIGN_IN_FIELDS = `id connectorId state url userCode needsCode error`;

export async function startSignIn(id: string): Promise<SignIn> {
  const data = await gql<{ startSignIn: SignIn }>(
    `mutation ($id: String!) { startSignIn(id: $id) { ${SIGN_IN_FIELDS} } }`,
    { id },
  );
  return data.startSignIn;
}

export async function loadSignIn(signInId: string): Promise<SignIn | null> {
  const data = await gql<{ signIn: SignIn | null }>(
    `query ($id: ID!) { signIn(signInId: $id) { ${SIGN_IN_FIELDS} } }`,
    { id: signInId },
  );
  return data.signIn;
}

export async function submitSignInCode(signInId: string, code: string): Promise<SignIn> {
  const data = await gql<{ submitSignInCode: SignIn }>(
    `mutation ($id: ID!, $code: String!) { submitSignInCode(signInId: $id, code: $code) { ${SIGN_IN_FIELDS} } }`,
    { id: signInId, code },
  );
  return data.submitSignInCode;
}

export async function cancelSignIn(signInId: string): Promise<boolean> {
  const data = await gql<{ cancelSignIn: boolean }>(
    `mutation ($id: ID!) { cancelSignIn(signInId: $id) }`,
    { id: signInId },
  );
  return data.cancelSignIn;
}

/* ------------------------------------------------------------ Pull requests --- */

/** The person's own GitHub account: what their token can do, never the token. */
export interface GithubAccount {
  login: string;
  name: string | null;
  avatarUrl: string | null;
  /** `github_pat_…a1B2`: enough to recognise the token, never enough to use it. */
  tokenHint: string;
  validatedAt: string;
  /** What probing found missing; empty when the token can do everything. */
  problems: string[];
}

export type PullRequestFilter = "OPEN" | "NEEDS_MY_REVIEW" | "MINE" | "BY_AGENTS" | "FAILING_CI" | "MERGED";
export type ReviewState = "DRAFT" | "REVIEW_REQUESTED" | "APPROVED" | "CHANGES_REQUESTED" | "MERGED" | "CLOSED";
export type CiState = "PASSING" | "FAILING" | "RUNNING" | "NONE";
/**
 * GitHub's conflict check against the base branch; `UNKNOWN` until asked, or while GitHub computes it. `CHECKING`
 * while a merge's stale answer waits on GitHub; `UNCONFIRMED` when GitHub never answered within the bound.
 */
export type MergeableState = "CLEAN" | "CONFLICTING" | "UNKNOWN" | "CHECKING" | "UNCONFIRMED";
export type MergeMethod = "MERGE" | "SQUASH" | "REBASE";
export type ReviewEvent = "APPROVE" | "REQUEST_CHANGES";
export type DiffSide = "LEFT" | "RIGHT";

export interface PullRequest {
  /** `<repoId>#<number>`. */
  id: string;
  repoId: string;
  /** `owner/repo`. */
  repoName: string;
  number: number;
  title: string;
  url: string;
  /** `open` or `closed`. */
  state: string;
  draft: boolean;
  merged: boolean;
  authorLogin: string;
  authorAvatarUrl: string | null;
  byAgent: boolean;
  headRef: string;
  headSha: string;
  baseRef: string;
  additions: number;
  deletions: number;
  changedFiles: number;
  reviewState: ReviewState;
  /** How many times a reviewer sent it back for changes; its review round is one more. */
  changesRequested: number;
  reviewRequestedFromMe: boolean;
  ciState: CiState;
  /** Whether it merges cleanly into `baseRef`; closed and merged ones are `UNKNOWN`. */
  mergeable: MergeableState;
  /** Commits the base has that the branch lacks; null when unknown, closed or merged. */
  behindBy: number | null;
  /** CI failed on the newest commit and the failed checks can be run again. */
  canRerunChecks: boolean;
  /** The branch is behind its base and can be brought up to date. */
  canUpdateBranch: boolean;
  /** Why neither upkeep action can be taken (no GitHub token); null when they can. */
  upkeepBlockedReason: string | null;
  createdAt: string;
  updatedAt: string;
  mergedAt: string | null;
  /** The task the pull request carries, when Hulahoop opened it. */
  issue: { id: string; key: string; title: string; status: IssueStatus } | null;
  /** The task's queued or running run, whose working diff can be watched. */
  liveRun: { id: string; agentId: string; status: string } | null;
}

/** The part of a task's pull request the task panel asks for. */
export type IssuePullRequest = Pick<
  PullRequest,
  | "id"
  | "repoId"
  | "repoName"
  | "number"
  | "url"
  | "state"
  | "merged"
  | "headSha"
  | "baseRef"
  | "ciState"
  | "mergeable"
  | "behindBy"
  | "canRerunChecks"
  | "canUpdateBranch"
  | "upkeepBlockedReason"
>;

export interface PullRequestFile {
  path: string;
  previousPath: string | null;
  /** `added`, `removed`, `modified` or `renamed`. */
  status: string;
  additions: number;
  deletions: number;
  /** GitHub's hunks; null for a binary or too large file. */
  patch: string | null;
}

export interface PullRequestComment {
  id: string;
  path: string;
  line: number;
  side: DiffSide;
  body: string;
  authorLogin: string;
  createdAt: string;
  /** Saved in Hulahoop, not on GitHub yet: it goes with the next review. */
  pending: boolean;
  /** Pending, and there is no token to send it with. */
  onlyInHulahoop: boolean;
}

export interface PullRequestReview {
  authorLogin: string;
  state: string;
  body: string | null;
  submittedAt: string | null;
}

export interface CheckRun {
  name: string;
  status: string;
  conclusion: string | null;
  url: string | null;
}

export interface PullRequestDetail {
  pullRequest: PullRequest;
  body: string | null;
  files: PullRequestFile[];
  comments: PullRequestComment[];
  reviews: PullRequestReview[];
  checks: CheckRun[];
  mergeMethods: MergeMethod[];
  lastMergeMethod: MergeMethod | null;
  canReview: boolean;
  reviewBlockedReason: string | null;
  /** An approval is also held while the conflict check is open; a change request follows `canReview`. */
  canApprove: boolean;
  approveBlockedReason: string | null;
  canMerge: boolean;
  mergeBlockedReason: string | null;
  /** Merged, and its branch in this repository is still on GitHub. */
  canDeleteBranch: boolean;
}

export interface RunDiff {
  runId: string;
  patch: string;
  sha: string;
  live: boolean;
  updatedAt: string;
}

export const GITHUB_ACCOUNT_FIELDS = `login name avatarUrl tokenHint validatedAt problems`;

export const PULL_REQUEST_FIELDS = `
  id repoId repoName number title url state draft merged authorLogin authorAvatarUrl byAgent
  headRef headSha baseRef additions deletions changedFiles reviewState changesRequested reviewRequestedFromMe ciState
  mergeable behindBy canRerunChecks canUpdateBranch upkeepBlockedReason createdAt updatedAt mergedAt
  issue { id key title status }
  liveRun { id agentId status }
`;

export const PULL_REQUEST_COMMENT_FIELDS = `id path line side body authorLogin createdAt pending onlyInHulahoop`;

export const PULL_REQUEST_DETAIL_FIELDS = `
  pullRequest { ${PULL_REQUEST_FIELDS} }
  body
  files { path previousPath status additions deletions patch }
  comments { ${PULL_REQUEST_COMMENT_FIELDS} }
  reviews { authorLogin state body submittedAt }
  checks { name status conclusion url }
  mergeMethods lastMergeMethod canReview reviewBlockedReason canApprove approveBlockedReason canMerge mergeBlockedReason canDeleteBranch
`;

/** The person's GitHub account, or null before they add a token. */
export async function loadGithubAccount(): Promise<GithubAccount | null> {
  const data = await gql<{ githubAccount: GithubAccount | null }>(
    `query { githubAccount { ${GITHUB_ACCOUNT_FIELDS} } }`,
  );
  return data.githubAccount;
}

/** The server checks the token against GitHub before sealing it, and refuses a bad one. */
export async function setGithubToken(token: string): Promise<GithubAccount> {
  const data = await gql<{ setGithubToken: GithubAccount }>(
    `mutation ($token: String!) { setGithubToken(token: $token) { ${GITHUB_ACCOUNT_FIELDS} } }`,
    { token },
  );
  return data.setGithubToken;
}

export async function clearGithubToken(): Promise<boolean> {
  const data = await gql<{ clearGithubToken: boolean }>(`mutation { clearGithubToken }`);
  return data.clearGithubToken;
}

/** From the server's cache, which it keeps in sync with GitHub on its own. */
export async function loadPullRequests(filter: PullRequestFilter): Promise<PullRequest[]> {
  const data = await gql<{ pullRequests: PullRequest[] }>(
    `query ($filter: PullRequestFilter!) { pullRequests(filter: $filter) { ${PULL_REQUEST_FIELDS} } }`,
    { filter },
  );
  return data.pullRequests;
}

/** The sidebar's count. It reads the server's cache, so the 2.5 s poll may ask for it. */
export async function loadOpenPullRequestCount(): Promise<number> {
  const data = await gql<{ openPullRequestCount: number }>(`query { openPullRequestCount }`);
  return data.openPullRequestCount;
}

export interface PullRequestSyncStatus {
  syncedAt: string | null;
  problems: string[];
}

export async function loadPullRequestSyncStatus(): Promise<PullRequestSyncStatus> {
  const data = await gql<{ pullRequestsSyncedAt: string | null; pullRequestSyncProblems: string[] }>(
    `query { pullRequestsSyncedAt pullRequestSyncProblems }`,
  );
  return { syncedAt: data.pullRequestsSyncedAt, problems: data.pullRequestSyncProblems };
}

/** Files, reviews, comments and checks, which the server reads from GitHub. */
export async function loadPullRequest(repoId: string, number: number): Promise<PullRequestDetail | null> {
  const data = await gql<{ pullRequest: PullRequestDetail | null }>(
    `query ($repoId: UUID!, $number: Int!) { pullRequest(repoId: $repoId, number: $number) { ${PULL_REQUEST_DETAIL_FIELDS} } }`,
    { repoId, number },
  );
  return data.pullRequest;
}

/** Ask the server to sync now; returns when it finished. */
export async function syncPullRequests(): Promise<string> {
  const data = await gql<{ syncPullRequests: string }>(`mutation { syncPullRequests }`);
  return data.syncPullRequests;
}

export interface PullRequestCommentInput {
  repoId: string;
  number: number;
  path: string;
  line: number;
  side: DiffSide;
  body: string;
}

export async function addPullRequestComment(input: PullRequestCommentInput): Promise<PullRequestComment> {
  const data = await gql<{ addPullRequestComment: PullRequestComment }>(
    `mutation ($repoId: UUID!, $number: Int!, $path: String!, $line: Int!, $side: DiffSide!, $body: String!) {
      addPullRequestComment(repoId: $repoId, number: $number, path: $path, line: $line, side: $side, body: $body) { ${PULL_REQUEST_COMMENT_FIELDS} }
    }`,
    { ...input },
  );
  return data.addPullRequestComment;
}

/** Only a pending comment can go; one on GitHub stays there. */
export async function deletePullRequestComment(id: string): Promise<boolean> {
  const data = await gql<{ deletePullRequestComment: boolean }>(
    `mutation ($id: ID!) { deletePullRequestComment(id: $id) }`,
    { id },
  );
  return data.deletePullRequestComment;
}

/** Sends the review with every pending line comment. `body` may be empty when comments carry it. */
export async function reviewPullRequest(
  repoId: string,
  number: number,
  event: ReviewEvent,
  body: string | null,
): Promise<PullRequestDetail> {
  const data = await gql<{ reviewPullRequest: PullRequestDetail }>(
    `mutation ($repoId: UUID!, $number: Int!, $event: ReviewEvent!, $body: String) {
      reviewPullRequest(repoId: $repoId, number: $number, event: $event, body: $body) { ${PULL_REQUEST_DETAIL_FIELDS} }
    }`,
    { repoId, number, event, body },
  );
  return data.reviewPullRequest;
}

/** `headSha` pins the merge to the head the person saw: GitHub refuses it if someone pushed since. */
export async function mergePullRequest(
  repoId: string,
  number: number,
  method: MergeMethod,
  headSha?: string | null,
): Promise<PullRequest> {
  const data = await gql<{ mergePullRequest: PullRequest }>(
    `mutation ($repoId: UUID!, $number: Int!, $method: MergeMethod!, $headSha: String) {
      mergePullRequest(repoId: $repoId, number: $number, method: $method, headSha: $headSha) { ${PULL_REQUEST_FIELDS} }
    }`,
    { repoId, number, method, headSha: headSha ?? null },
  );
  return data.mergePullRequest;
}

/** Deletes the branch a merged pull request left on GitHub. */
export async function deletePullRequestBranch(repoId: string, number: number): Promise<PullRequestDetail> {
  const data = await gql<{ deletePullRequestBranch: PullRequestDetail }>(
    `mutation ($repoId: UUID!, $number: Int!) {
      deletePullRequestBranch(repoId: $repoId, number: $number) { ${PULL_REQUEST_DETAIL_FIELDS} }
    }`,
    { repoId, number },
  );
  return data.deletePullRequestBranch;
}

// --- people: sign-in, members, registration, personal tokens ---------------

export type Role = "owner" | "member";
export type RegistrationMode = "closed" | "invite" | "open";

export interface Me {
  id: string;
  name: string;
  email: string | null;
  role: Role;
}

export interface Member {
  userId: string;
  name: string;
  email: string | null;
  role: Role;
}

export interface ApiToken {
  id: string;
  name: string;
  createdAt: string;
}

/** Posts to one of the server's public `/auth/*` routes and returns the token it answers with. */
async function authRequest(server: string, path: string, body: Record<string, unknown>): Promise<string> {
  const url = normalizeServer(server);
  let response: Response;
  try {
    response = await fetch(`${url}${path}`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(body),
    });
  } catch {
    throw new Error(`could not reach ${url}. Is the server running, and does it listen on that address?`);
  }
  const payload = await response.json().catch(() => ({}));
  if (!response.ok) {
    throw new Error(
      response.status === 401 ? "wrong email or password" : (payload.error ?? `${url} answered ${response.status}`),
    );
  }
  return payload.token as string;
}

/** A session token is a bearer like any other: it is saved as the connection's token. */
export async function signIn(server: string, email: string, password: string): Promise<void> {
  const token = await authRequest(server, "/auth/login", { email, password });
  await probe(server, token);
  saveRemote(server, token);
}

/** Registration is open, or the person holds an invite from an owner. */
export async function signUp(
  server: string,
  person: { name: string; email: string; password: string; invite?: string },
): Promise<void> {
  const token = await authRequest(server, "/auth/signup", { ...person, invite: person.invite || null });
  await probe(server, token);
  saveRemote(server, token);
}

/** Forgets this device's session on the server, then the saved connection. */
export async function signOut(): Promise<void> {
  const { url, token } = await connect();
  await fetch(`${url}/auth/logout`, { method: "POST", headers: { authorization: `Bearer ${token}` } }).catch(
    () => undefined,
  );
  forgetRemoteServer();
}

export async function loadMe(): Promise<Me> {
  return (await gql<{ me: Me }>(`query { me { id name email role } }`)).me;
}

export async function loadRegistration(): Promise<RegistrationMode> {
  return (await gql<{ registration: RegistrationMode }>(`query { registration }`)).registration;
}

export async function setRegistration(mode: RegistrationMode): Promise<void> {
  await gql(`mutation ($mode: String!) { setRegistration(mode: $mode) }`, { mode });
}

export async function loadMembers(workspaceId: string): Promise<Member[]> {
  const data = await gql<{ workspaceMembers: Member[] }>(
    `query ($workspaceId: UUID!) { workspaceMembers(workspaceId: $workspaceId) { userId name email role } }`,
    { workspaceId },
  );
  return data.workspaceMembers;
}

export async function setMemberRole(workspaceId: string, userId: string, role: Role): Promise<void> {
  await gql(
    `mutation ($workspaceId: UUID!, $userId: UUID!, $role: String!) { setMemberRole(workspaceId: $workspaceId, userId: $userId, role: $role) }`,
    { workspaceId, userId, role },
  );
}

export async function removeMember(workspaceId: string, userId: string): Promise<void> {
  await gql(`mutation ($workspaceId: UUID!, $userId: UUID!) { removeMember(workspaceId: $workspaceId, userId: $userId) }`, {
    workspaceId,
    userId,
  });
}

/** A single-use invite code; whoever enters it on the sign-up form joins with `role`. */
export async function createInvite(role: Role): Promise<string> {
  const { url, token } = await connect();
  const response = await fetch(`${url}/auth/invites`, {
    method: "POST",
    headers: { "content-type": "application/json", authorization: `Bearer ${token}` },
    body: JSON.stringify({ role }),
  });
  const payload = await response.json().catch(() => ({}));
  if (!response.ok) throw new Error(payload.error ?? `the server answered ${response.status}`);
  return payload.token as string;
}

export async function loadApiTokens(): Promise<ApiToken[]> {
  return (await gql<{ apiTokens: ApiToken[] }>(`query { apiTokens { id name createdAt } }`)).apiTokens;
}

/** The token's value comes back once; only its hash is kept. */
export async function createApiToken(name: string): Promise<string> {
  const data = await gql<{ createApiToken: { token: string } }>(
    `mutation ($name: String!) { createApiToken(name: $name) { id token } }`,
    { name },
  );
  return data.createApiToken.token;
}

export async function revokeApiToken(id: string): Promise<void> {
  await gql(`mutation ($id: UUID!) { revokeApiToken(id: $id) }`, { id });
}

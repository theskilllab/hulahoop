import type { ToolFolder } from "../toolFolders";
import { gql } from "./core";
import { SKILL_FIELDS } from "./skills";
import type { Skill } from "./skills";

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

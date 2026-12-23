/* eslint-disable max-lines -- longer than the limit when it was set; split it */
import { connect, forgetRemoteServer, gql, normalizeServer, probe, saveRemote } from "./api/core";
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
export {
  loadWorkspace,
  createWorkspace,
  updateWorkspace,
  createProject,
  updateProject,
  setProjectPrefix,
  unlinkRepo,
  loadGithubRepos,
  loadGithubInstallations,
  addRepo,
  setBaseBookmark,
  fetchRepo,
  loadModels,
} from "./api/workspace";
export type {
  Repo,
  Agent,
  ModelOption,
  Project,
  Workspace,
  WorkspaceSnapshot,
  NewRepo,
  GithubRepo,
  GithubPermission,
  GithubInstallation,
} from "./api/workspace";
export {
  SKILL_FIELDS,
  loadSkills,
  createSkill,
  updateSkill,
  deleteSkill,
  loadSkillUsage,
  loadAgentSkills,
  setAgentSkills,
  setAgentInstructions,
} from "./api/skills";
export type { Skill } from "./api/skills";
export { loadWorkflow, saveWorkflow } from "./api/workflow";
export type { WorkflowSection, WorkflowDoc } from "./api/workflow";
export { loadLumiMessages, askLumi, setWorkspaceLumi } from "./api/lumi";
export type { LumiSource, LumiArtifactSource, LumiMessage } from "./api/lumi";
export {
  deleteArtifact,
  MILESTONE_FIELDS,
  loadMilestones,
  ARTIFACT_FIELDS,
  loadArtifacts,
  uploadArtifact,
  addArtifactFiles,
  PartialArtifactError,
  createArtifact,
  updateArtifact,
  moveArtifact,
  removeArtifactFile,
  fetchArtifactBlob,
  downloadArtifact,
} from "./api/artifacts";
export type { Milestone, Artifact, ArtifactFile } from "./api/artifacts";
export { loadCostReport, saveCostSettings, saveCostPlan } from "./api/cost";
export type { CostTotals, CostCohort, CostReport } from "./api/cost";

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

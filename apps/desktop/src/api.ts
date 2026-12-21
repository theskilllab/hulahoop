/* eslint-disable max-lines -- longer than the limit when it was set; split it */
import { localTimes } from "./moments";
import { hasDesktopShell, isMobileShell } from "./shell";
import { outdatedMessage, reportOutdated, unknownToServer } from "./serverAge";
import type { Effort } from "./effortRoll";
import type { ToolFolder } from "./toolFolders";
import type { LumiAction, LumiSkipped } from "./lumiApi";
import type { ProposalTask } from "./proposals";
import type { CreatedRoutine } from "./routineApi";
import type { SendOnOffer } from "./sendOnApi";

/** The six columns of the board, plus the states a task can leave it through. */
export type IssueStatus =
  | "backlog"
  | "todo"
  | "in_progress"
  | "in_review"
  | "blocked"
  | "done"
  | "cancelled";

export interface Connection {
  /** The server's GraphQL endpoint root, like `http://127.0.0.1:51234`. */
  url: string;
  token: string;
  dataDir: string;
  /** What to show in the rail: a host name, or `local`. */
  label: string;
}

/** One question a decision model was asked about a run. */
export interface RunDecision {
  /** `turn_ending`, `needs_person` or `failure`. */
  kind: string;
  answer: string | null;
  probability: number | null;
  /** What the turn recorded itself: `done`, `approved`, `changes_requested`, `question` or `none`; a failure's keyword match. */
  marker?: string | null;
  /** True when Hulahoop acted on the answer. */
  used: boolean;
  /** The model's short name: "Jev", "Clef". */
  reader: string;
}

export interface Run {
  id: string;
  /** The task the run belongs to; only the detail query asks for it. */
  issueId?: string;
  /** Who ran it. Every run records its agent, so a roster can read its own history. */
  agentId: string;
  status: string;
  /** The turn whose work this one started from; running an agent again reuses it. */
  parentRunId?: string | null;
  attempt: number;
  adapter: string;
  flags: string[];
  headBookmark: string | null;
  headRevision: string | null;
  diffSha: string | null;
  commitName: string | null;
  commitEmail: string | null;
  prUrl: string | null;
  prNumber: number | null;
  /** Set when the task is blocked, naming what it waits for. */
  blockedBy: string | null;
  projectName: string | null;
  error: string | null;
  tokensIn: number;
  tokensOut: number;
  startedAt: string | null;
  finishedAt: string | null;
  /** The agent's own closing note, markdown. Only the detail query asks for it. */
  summary?: string | null;
  model?: string | null;
  actualModel?: string | null;
  modelTurns?: number | null;
  toolCalls?: number | null;
  apiEquivalentUsd?: number | null;
  cacheReadTokens?: number | null;
  failureCategory?: string | null;
  /** Lines the run's head adds and removes against the base; null when it
   *  published none. Only the detail query asks for them. */
  additions?: number | null;
  deletions?: number | null;
  /** What a decision model read about the run; empty when none is connected. */
  decisions?: RunDecision[];
  createdAt?: string;
  /** What the run signed in with: a connector name such as `Claude subscription`,
   *  or `host login`. Null for runs from before it was recorded. */
  credentialSource?: string | null;
  /** What the turn ran under: the sandbox's fingerprint, `on` before the runner
   *  reported it, or `off` when the server ran agents without the sandbox. */
  sandbox?: string | null;
  /** Why a queued run has not started yet, in a short sentence: `Needs 3.1 GB
   *  more memory to start`. Null once it runs. */
  waitReason?: string | null;
  /** The figures behind `waitReason`, for its tooltip; null when it has none. */
  waitDetail?: string | null;
  /** True while the run is running and waits for the build room it asked
   *  for; `waitReason` then says why it waits. */
  waitingForRoom?: boolean;
  /** When a run held in the queue tries again; the app words it in local
   *  time. Null unless the run is queued and held. */
  waitUntil?: string | null;
  /** What the run used of the host, as the runner measured it. */
  peakMemoryBytes?: number | null;
  cpuCores?: number | null;
  diskGrowthBytes?: number | null;
}

/** One normalized line of a run's transcript. */
export interface TranscriptEntry {
  seq: number;
  /** `prompt`, `thinking`, `text`, `tool_call`, `tool_result`, `error` or `done`. */
  kind: string;
  text: string;
  tool: string | null;
  input: string | null;
  output: string | null;
  toolId: string | null;
  isError: boolean;
}

export interface TranscriptPage {
  entries: TranscriptEntry[];
  lastSeq: number;
  live: boolean;
}

export interface Review {
  id: string;
  reviewedRunId: string;
  reviewerRunId: string;
  verdict: string;
  body: string;
  createdAt: string;
}

export interface Comment {
  id: string;
  /** The agent's name, or `you` for a person. */
  author: string;
  authorType: string;
  body: string;
  pinned: boolean;
  createdAt: string;
  /** The run that wrote it, for an agent's summary, question or verdict. */
  runId?: string | null;
  /** The question or blocked reason this comment answers. */
  answersCommentId?: string | null;
  /** The comment this one replies to: an agent's first words of a turn that comment started. */
  repliesToCommentId?: string | null;
  mentions?: Mention[];
}

export interface Mention {
  type: "agent" | "lumi";
  id: string;
  name: string;
}

export interface Assignee {
  type: "human" | "agent";
  id: string;
  name: string;
}

export interface IssueStats {
  runs: number;
  failedRuns: number;
  turns: number;
  toolCalls: number;
  tokens: number;
  apiEquivalentUsd: number;
  activeMinutes: number;
}

/** The decision model's reading of a failed run. The list query asks only for `text`, `quote` and `reader`. */
export interface StuckReason {
  /** What happened, in Hulahoop's words. */
  text: string;
  /** The line of the run's output it relied on, verbatim. */
  quote: string;
  /** The model's short name, such as "Jev". */
  reader: string;
  quoteFrom?: string;
  action?: string | null;
  probability?: number;
}

export interface Issue {
  id: string;
  /** `BAL-15`: the project's prefix and the number inside it. */
  key: string;
  number: number;
  projectId: string | null;
  projectPrefix: string | null;
  milestoneId: string | null;
  title: string;
  body: string;
  status: IssueStatus;
  priority: string;
  /** `YYYY-MM-DD`, or null. */
  dueDate: string | null;
  assignee?: Assignee | null;
  fileCount?: number;
  stats?: IssueStats;
  attempt: number;
  runCount: number;
  mergeRevision: string | null;
  prUrl: string | null;
  prNumber: number | null;
  /** The cached row of the task's pull request; only the detail query asks for it. */
  pullRequest?: IssuePullRequest | null;
  pinnedCommentId: string | null;
  /** The pinned comment itself: an agent's question, or the server's reason for stopping the task. */
  pinnedComment?: Comment | null;
  /** The question Lumi left open on the task for a person; null when none waits. */
  lumiQuestion?: { id: string; body: string; createdAt: string } | null;
  /** When the task last changed; every status move sets it. */
  updatedAt: string;
  /** Why a blocked task's failed run failed, as the decision model read it; null without a reading. */
  stuckReason?: StuckReason | null;
  /** Set when the task is blocked, naming what it waits for. */
  blockedBy: string | null;
  projectName: string | null;
  /** Keys of the unsettled tasks that must merge before this one. */
  mergeAfter: string[];
  /** Keys of the unsettled tasks that merge after this one. */
  mergeBefore: string[];
  /** The task this one is a sub-task of; null for a top-level task. Only the
   *  detail query carries its title. */
  parent?: { id: string; key: string; title?: string; priority?: string } | null;
  /** Its sub-tasks, in their order; empty when it is not a parent. */
  subTasks?: SubTaskSummary[];
  /** The proposal it was filed from; null for a task no proposal became. Detail query only. */
  proposedFrom?: { proposedBy: string | null; reason: string; fromTask: ProposalTask | null } | null;
  /** Blocked only because every unfinished sub-task is: nothing on it can be answered or resumed. */
  waitsOnSubTasks?: boolean;
  /** What answering without a turn would do; null when the task cannot be sent on. Detail query only. */
  sendOn?: SendOnOffer | null;
  /** Whether the comment box offers "Comment and resume": where the plain Resume is. Detail query only. */
  resumeOffered?: boolean;
  /** Marked Ready by a person; only read for a task in Backlog. Detail query only. */
  ready?: boolean;
  /** The turn the current status is on; null when no turn line applies. */
  turnNumber?: number | null;
  /** How many turns the current status may take (`Turns:` in the workflow). */
  turnLimit?: number;
  /** The agent a start without a chosen agent would run now; null when the workflow names nobody. */
  nextAgent?: { id: string; name: string } | null;
  /** Where the workflow document says this status may go. */
  moves?: IssueStatus[];
  /** Runs used since a person last allowed more; at `runLimit` no agent starts. */
  runsSinceCap?: number;
  /** Runs the cap leaves out: cancelled by a person, or lost to the runner or server. */
  runsExcludedFromCap?: number;
  runLimit?: number;
  runs: Run[];
  /** Every run of its sub-tasks, newest first; only the detail query carries them. */
  subTaskRuns?: Run[];
  /** Its own effort and its sub-tasks', with their total; only the detail query carries it. */
  effort?: Effort;
  /** The changes Lumi made on the task; only the detail query carries them. */
  lumiActions?: LumiAction[];
  reviews: Review[];
  comments: Comment[];
  currentRun: Run | null;
}

/** What the board and the list draw: scalars, a file count, the declared moves and
 *  whether a run is live. The body and the turn queue only matter to the open task. */
export type IssueSummary = Omit<
  Issue,
  | "body"
  | "turnNumber"
  | "turnLimit"
  | "nextAgent"
  | "runsSinceCap"
  | "runsExcludedFromCap"
  | "runLimit"
  | "runs"
  | "reviews"
  | "comments"
  | "currentRun"
  | "stats"
  | "parent"
  | "subTasks"
> & {
  currentRun: Pick<Run, "id" | "agentId" | "status" | "waitReason" | "waitUntil" | "waitingForRoom"> | null;
  /** The task this one is a sub-task of, with the priority it ranks by; null
   *  for a top-level task. */
  parent: { id: string; key: string; priority?: string } | null;
  /** Its sub-tasks, in their order; empty when it is not a parent. */
  subTasks: SubTaskSummary[];
};

/** A sub-task as its parent's card shows it: enough for the marker and its menu. */
export interface SubTaskSummary {
  id: string;
  key: string;
  title: string;
  status: IssueStatus;
  assignee: Assignee | null;
  currentRun: Pick<Run, "id" | "agentId" | "status" | "waitReason" | "waitingForRoom"> | null;
}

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

let connection: Connection | null = null;

const REMOTE_KEY = "hulahoop.remote";

interface SavedRemote {
  url: string;
  token: string;
}

/** A server saved from the connect screen; work runs wherever it listens. */
/** Where the chosen workspace is remembered between reloads. */
/// Calls a Rust command. Only the desktop shell has them, so every caller must
/// tolerate a failure: the same screen has to work in a plain browser tab.
export async function invoke<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  const bridge = (window as unknown as { __TAURI_INTERNALS__?: { invoke: (c: string, a?: unknown) => Promise<T> } })
    .__TAURI_INTERNALS__;
  if (!bridge) throw new Error("this build has no desktop shell");
  return (await bridge.invoke(command, args)) as T;
}

export const WORKSPACE_KEY = "hulahoop.workspace";

export function savedRemote(): SavedRemote | null {
  const raw = localStorage.getItem(REMOTE_KEY);
  if (!raw) return null;
  try {
    const parsed = JSON.parse(raw) as SavedRemote;
    return parsed.url && parsed.token ? parsed : null;
  } catch {
    return null;
  }
}

export function saveRemote(url: string, token: string) {
  localStorage.setItem(
    REMOTE_KEY,
    JSON.stringify({ url: normalizeServer(url), token: token.trim() }),
  );
  connection = null;
}

/** Forget the saved host and fall back to the server this machine runs. */
export function forgetRemoteServer() {
  localStorage.removeItem(REMOTE_KEY);
  connection = null;
}

function labelFor(url: string): string {
  try {
    return new URL(url).host;
  } catch {
    return url;
  }
}

/**
 * Where the work runs. A saved host wins, because that is the one the person
 * chose; otherwise the Tauri shell's own server answers, and a browser dev build
 * falls back to the port and token pasted from a connection file.
 */
export async function connect(): Promise<Connection> {
  if (connection) return connection;

  const saved = savedRemote();
  if (saved) {
    connection = {
      url: saved.url,
      token: saved.token,
      dataDir: "",
      label: labelFor(saved.url),
    };
    return connection;
  }

  if (hasDesktopShell()) {
    const { invoke } = await import("@tauri-apps/api/core");
    const info = await invoke<Connection>("connection");
    connection = info;
    return info;
  }

  const url = localStorage.getItem("hulahoop.url") ?? "";
  const port = Number(localStorage.getItem("hulahoop.port") ?? 0);
  const token = localStorage.getItem("hulahoop.token") ?? "";
  if ((!url && !port) || !token) {
    throw new Error(
      "No server yet. Start one on any machine and connect to it: `hulahoop-server --listen 0.0.0.0 --port 5123` prints the token with --print-connection.",
    );
  }
  const base = url || `http://127.0.0.1:${port}`;
  connection = { url: base, token, dataDir: "", label: labelFor(base) };
  return connection;
}

/** One cheap query, so a wrong host or token fails at the connect screen. */
/**
 * What people type in the connect screen: `192.168.1.19:9000`, `http://host:9000/`,
 * or a full URL. Without a scheme, `fetch("192.168.1.19:9000/graphql")` is parsed as
 * the custom scheme `192.168.1.19`, and WebKit reports that as "The string did not
 * match the expected pattern" — an error that says nothing about the real problem.
 */
export function normalizeServer(input: string): string {
  const trimmed = input.trim().replace(/\/+$/, "");
  if (!trimmed) {
    throw new Error("enter the server address, for example 192.168.1.19:9000");
  }
  // iOS refuses plain http and the app asks for no exception.
  const scheme = isMobileShell() ? "https" : "http";
  const withScheme = trimmed.includes("://") ? trimmed : `${scheme}://${trimmed}`;
  let parsed: URL;
  try {
    parsed = new URL(withScheme);
  } catch {
    throw new Error(`"${input}" is not a server address; try 192.168.1.19:9000`);
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    throw new Error(`use http:// or https://, not ${parsed.protocol}`);
  }
  if (!parsed.hostname) {
    throw new Error(`"${input}" has no host; try 192.168.1.19:9000`);
  }
  return `${parsed.protocol}//${parsed.host}`;
}

export async function probe(server: string, token: string): Promise<void> {
  const url = normalizeServer(server);
  const trimmed = token.trim();
  if (!trimmed) {
    throw new Error("enter the token the server printed");
  }
  let response: Response;
  try {
    response = await fetch(`${url}/graphql`, {
      method: "POST",
      headers: { "content-type": "application/json", authorization: `Bearer ${trimmed}` },
      body: JSON.stringify({ query: "{ workspaces { id name } }" }),
    });
  } catch {
    throw new Error(`could not reach ${url}. Is the server running, and does it listen on that address?`);
  }
  if (!response.ok) {
    throw new Error(`${url} answered ${response.status}; check the token`);
  }
  const payload = await response.json();
  if (payload.errors?.length) {
    throw new Error(payload.errors.map((e: { message: string }) => e.message).join("\n"));
  }
}

export class GqlError extends Error {}

export async function gql<T>(query: string, variables?: Record<string, unknown>): Promise<T> {
  const { url, token } = await connect();
  const controller = new AbortController();
  const timeout = setTimeout(() => controller.abort(), 30_000);
  try {
    const response = await fetch(`${url}/graphql`, {
      method: "POST",
      headers: { "content-type": "application/json", authorization: `Bearer ${token}` },
      body: JSON.stringify({ query, variables }),
      signal: controller.signal,
    });
    const payload = await response.json();
    if (payload.errors?.length) {
      const messages: string[] = payload.errors.map((e: { message: string }) => e.message);
      if (unknownToServer(messages)) {
        reportOutdated();
        throw new GqlError(outdatedMessage(query), { cause: messages.join("\n") });
      }
      throw new GqlError(localTimes(messages.join("\n")));
    }
    return payload.data as T;
  } finally {
    clearTimeout(timeout);
  }
}

const RUN_FIELDS = `id agentId status attempt adapter flags headBookmark headRevision diffSha commitName commitEmail prUrl prNumber error tokensIn tokensOut startedAt finishedAt credentialSource sandbox waitReason waitingForRoom peakMemoryBytes cpuCores diskGrowthBytes`;

/** The light shape every list of tasks asks for, every few seconds: no body,
 *  no turn queue, no nested runs or comments. */
export const ISSUE_SUMMARY_FIELDS = `
  id key number projectId projectPrefix milestoneId
  title status priority dueDate attempt runCount mergeRevision pinnedCommentId
  blockedBy projectName prUrl prNumber fileCount mergeAfter mergeBefore
  assignee { type id name }
  moves updatedAt
  pinnedComment { id author authorType body pinned createdAt }
  lumiQuestion { id body createdAt }
  stuckReason { text quote reader } waitsOnSubTasks
  currentRun { id agentId status waitReason waitUntil waitingForRoom }
  parent { id key priority }
  subTasks { id key title status assignee { type id name } currentRun { id agentId status waitReason waitingForRoom } }
`;

const STATS_FIELDS = `runs failedRuns turns toolCalls tokens apiEquivalentUsd activeMinutes`;

/** A run as the task panel's Activity shows it. */
const RUN_DETAIL_FIELDS = `${RUN_FIELDS} issueId summary model actualModel modelTurns toolCalls apiEquivalentUsd cacheReadTokens failureCategory additions deletions parentRunId createdAt decisions { kind answer probability marker used reader }`;

/** A Lumi action's fields; the Lumi panel and a task's activity both list actions. */
export const LUMI_ACTION_FIELDS =
  "id state text activity reason group task { issueId key title } undo for forMe createdAt";

/** Everything the task panel shows, fetched for the one task that is open. */
export const ISSUE_DETAIL_FIELDS = `
  id key number projectId projectPrefix milestoneId
  title body status priority dueDate attempt runCount mergeRevision pinnedCommentId
  blockedBy projectName prUrl prNumber fileCount
  pullRequest { id repoId repoName number url state merged headSha baseRef ciState mergeable behindBy canRerunChecks canUpdateBranch upkeepBlockedReason }
  mergeAfter mergeBefore
  parent { id key title priority } waitsOnSubTasks sendOn { asker nextAgent status } resumeOffered ready
  proposedFrom { proposedBy reason fromTask { id key title } }
  subTasks { id key title status assignee { type id name } currentRun { id agentId status waitReason waitingForRoom } }
  assignee { type id name }
  stats { ${STATS_FIELDS} }
  effort { total { ${STATS_FIELDS} } tasks { issue { id key title status } stats { ${STATS_FIELDS} } } }
  runs { ${RUN_DETAIL_FIELDS} }
  subTaskRuns { ${RUN_DETAIL_FIELDS} }
  lumiActions { ${LUMI_ACTION_FIELDS} }
  reviews { id reviewedRunId reviewerRunId verdict body createdAt }
  comments(newestFirst: true) { id author authorType body pinned createdAt runId answersCommentId repliesToCommentId mentions { type id name } }
  turnNumber turnLimit nextAgent { id name } runsSinceCap runsExcludedFromCap runLimit moves
  currentRun { ${RUN_FIELDS} waitDetail waitUntil }
`;

/** How many runs share the host and the room the runner last reported. */
export interface RunnerCapacity {
  running: number;
  waiting: number;
  freeMemoryBytes: number;
  freeDiskBytes: number;
  freeCpuCores: number;
  maxRuns: number | null;
  /** Runs whose builds are paused until the host has memory again. */
  paused: number;
  reportedAt: string;
  /** How much more room the first queued run needs before it starts, of
   *  what (`memory` or `disk`), and the sentence its task shows. Null when
   *  nothing waits, or it waits for something other than room. */
  shortBytes?: number | null;
  shortOf?: string | null;
  shortReason?: string | null;
}

/** Null when no runner has reported in the last thirty seconds. */
export async function loadRunnerCapacity(): Promise<RunnerCapacity | null> {
  const data = await gql<{ runnerCapacity: RunnerCapacity | null }>(
    `query { runnerCapacity { running waiting freeMemoryBytes freeDiskBytes freeCpuCores maxRuns paused reportedAt shortBytes shortOf shortReason } }`,
  );
  return data.runnerCapacity;
}

/** Bytes the way the board writes them: decimal gigabytes, one decimal. */
export function fmtGb(bytes: number): string {
  return `${(bytes / 1e9).toFixed(1)} GB`;
}

/** The workspace's tasks. Done and cancelled ones stay on the server unless asked for;
 *  `topLevel` leaves every sub-task out, so each reads only nested in its parent.
 *  The app loads one list and Parents is drawn from it. When the list is paged, that one
 *  list is the paged one and Parents asks for `topLevel` through it, never in a second
 *  request beside it. */
export async function loadBoard(workspaceId: string, includeDone = false, topLevel = false): Promise<IssueSummary[]> {
  const data = await gql<{ issues: IssueSummary[] }>(
    `query ($workspaceId: UUID!, $includeDone: Boolean!, $topLevel: Boolean!) { issues(workspaceId: $workspaceId, includeDone: $includeDone, topLevel: $topLevel) { ${ISSUE_SUMMARY_FIELDS} } }`,
    { workspaceId, includeDone, topLevel },
  );
  return data.issues;
}

/** How many done tasks the Active view leaves out. `filter` is the Tasks project filter: project ids and/or "none"; [] = all. */
export async function loadDoneIssueCount(workspaceId: string, filter: string[]): Promise<number> {
  const data = await gql<{ doneIssueCount: number }>(
    `query ($workspaceId: UUID!, $projectIds: [UUID!], $noProject: Boolean!) { doneIssueCount(workspaceId: $workspaceId, projectIds: $projectIds, noProject: $noProject) }`,
    {
      workspaceId,
      projectIds: filter.filter((id) => id !== "none"),
      noProject: filter.includes("none"),
    },
  );
  return data.doneIssueCount;
}

/** The task asked for is gone (deleted), as opposed to a failed request. */
export class IssueGoneError extends Error {}

export async function loadIssueDetail(id: string): Promise<Issue> {
  const data = await gql<{ issue: Issue | null }>(`query ($id: UUID!) { issue(id: $id) { ${ISSUE_DETAIL_FIELDS} } }`, { id });
  if (!data.issue) throw new IssueGoneError("This task no longer exists.");
  return data.issue;
}

/** A page of a run's transcript after `afterSeq`; poll with `lastSeq` while `live`. */
export async function loadTranscript(runId: string, afterSeq: number): Promise<TranscriptPage> {
  const data = await gql<{ run: { transcript: TranscriptPage } | null }>(
    `query ($id: UUID!, $afterSeq: Int!) { run(id: $id) { transcript(afterSeq: $afterSeq) { entries { seq kind text tool input output toolId isError } lastSeq live } } }`,
    { id: runId, afterSeq },
  );
  return data.run?.transcript ?? { entries: [], lastSeq: afterSeq, live: false };
}

export interface CreateIssueInput {
  workspaceId: string;
  projectId: string | null;
  title: string;
  body: string;
  priority: string;
  dueDate: string | null;
  assigneeType: "human" | "agent" | null;
  assigneeId: string | null;
  /** A milestone of the same workspace, or none. */
  milestoneId: string | null;
}

export async function createIssue(input: CreateIssueInput): Promise<IssueSummary> {
  const data = await gql<{ createIssue: IssueSummary }>(
    `mutation ($workspaceId: UUID!, $projectId: UUID, $title: String!, $body: String!, $priority: String, $dueDate: String, $assigneeType: String, $assigneeId: String, $milestoneId: UUID) {
      createIssue(workspaceId: $workspaceId, projectId: $projectId, title: $title, body: $body, priority: $priority, dueDate: $dueDate, assigneeType: $assigneeType, assigneeId: $assigneeId, milestoneId: $milestoneId) { ${ISSUE_SUMMARY_FIELDS} }
    }`,
    { ...input },
  );
  return data.createIssue;
}

/**
 * Only the keys present change; `null` clears due date and assignee.
 *
 * The server reads an argument that is written into the document but has no
 * variable as `null`, and for `dueDate` and `assigneeType` that means clear.
 * So each group gets its own document that names only its own arguments.
 */
export async function updateIssue(
  id: string,
  patch: {
    title?: string;
    body?: string;
    priority?: string;
    dueDate?: string | null;
    assigneeType?: string | null;
    assigneeId?: string | null;
    /** A project brings its first repository; `null` leaves the task with no project and no checkout. */
    projectId?: string | null;
  },
): Promise<void> {
  const { title, body, priority } = patch;
  if (title !== undefined || body !== undefined || priority !== undefined) {
    await gql(
      `mutation ($id: UUID!, $title: String, $body: String, $priority: String) {
        updateIssue(id: $id, title: $title, body: $body, priority: $priority) { id }
      }`,
      { id, title, body, priority },
    );
  }
  if ("dueDate" in patch) {
    await gql(`mutation ($id: UUID!, $dueDate: String) { updateIssue(id: $id, dueDate: $dueDate) { id } }`, {
      id,
      dueDate: patch.dueDate ?? null,
    });
  }
  if ("assigneeType" in patch) {
    await gql(
      `mutation ($id: UUID!, $assigneeType: String, $assigneeId: String) {
        updateIssue(id: $id, assigneeType: $assigneeType, assigneeId: $assigneeId) { id }
      }`,
      { id, assigneeType: patch.assigneeType ?? null, assigneeId: patch.assigneeId ?? null },
    );
  }
  if ("projectId" in patch) {
    await gql(`mutation ($id: UUID!, $projectId: UUID) { updateIssue(id: $id, projectId: $projectId) { id } }`, {
      id,
      projectId: patch.projectId ?? null,
    });
  }
}

/** Moves a task; the status it ends in, which for a parent is the one its sub-tasks give it. */
export async function moveIssue(issueId: string, status: string): Promise<{ id: string; status: IssueStatus }> {
  const data = await gql<{ moveIssue: { id: string; status: IssueStatus } }>(
    `mutation ($issueId: UUID!, $status: String!) { moveIssue(issueId: $issueId, status: $status) { id status } }`,
    { issueId, status },
  );
  return data.moveIssue;
}

/** Mark a task in Backlog Ready, or with `false`, Unplanned. The server refuses any other status. */
export async function setIssueReady(issueId: string, ready: boolean): Promise<{ id: string; ready: boolean }> {
  const data = await gql<{ setIssueReady: { id: string; ready: boolean } }>(
    `mutation ($issueId: UUID!, $ready: Boolean!) { setIssueReady(issueId: $issueId, ready: $ready) { id ready } }`,
    { issueId, ready },
  );
  return data.setIssueReady;
}

export async function addComment(issueId: string, body: string): Promise<void> {
  await gql(`mutation ($issueId: UUID!, $body: String!) { addComment(issueId: $issueId, body: $body) { id } }`, {
    issueId,
    body,
  });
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

/** A run seen from the workspace, for Activity and Cost control. */
export interface RecentRun {
  id: string;
  issueId: string;
  agentId: string;
  status: string;
  adapter: string;
  /** The model the run was given, frozen at spawn. */
  model: string;
  attempt: number;
  tokensIn: number;
  tokensOut: number;
  error: string | null;
  startedAt: string | null;
  finishedAt: string | null;
  headBookmark?: string | null;
}

export async function loadRecentRuns(workspaceId: string, limit = 120): Promise<RecentRun[]> {
  const data = await gql<{ recentRuns: RecentRun[] }>(
    `query ($w: UUID!, $n: Int) { recentRuns(workspaceId: $w, limit: $n) {
      id issueId agentId status adapter model attempt tokensIn tokensOut error startedAt finishedAt headBookmark
    } }`,
    { w: workspaceId, n: limit },
  );
  return data.recentRuns;
}

/** One line of an agent's activity log, worded by the server. */
export interface ActivityLine {
  /** `<run id>:start`, `<run id>:end` or `pull:<job id>`. */
  id: string;
  at: string;
  /** picked_up, pull_request, finished, asked, failed, timed_out or stopped. */
  kind: string;
  text: string;
  failed: boolean;
  runId: string;
  runStatus: string;
  issueKey: string;
}

/** A page of an agent's log, newest first, and whether older lines exist. */
export interface AgentActivity {
  lines: ActivityLine[];
  more: boolean;
}

/** A page of the agent's log: the newest, or the lines older than `before`. */
export async function loadAgentActivity(
  workspaceId: string,
  agentId: string,
  before?: string,
  limit = 50,
): Promise<AgentActivity> {
  const data = await gql<{ agentActivity: AgentActivity }>(
    `query ($w: UUID!, $a: UUID!, $n: Int, $b: DateTime) { agentActivity(workspaceId: $w, agentId: $a, limit: $n, before: $b) {
      lines { id at kind text failed runId runStatus issueKey } more
    } }`,
    { w: workspaceId, a: agentId, n: limit, b: before ?? null },
  );
  return data.agentActivity;
}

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

export async function loadWorkspaceIssues(workspaceId: string, includeDone = false): Promise<IssueSummary[]> {
  return loadBoard(workspaceId, includeDone);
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

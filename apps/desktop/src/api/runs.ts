import { gql } from "./core";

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

/** A run's fields as a task's current run asks for them; the task queries build on it. */
export const RUN_FIELDS = `id agentId status attempt adapter flags headBookmark headRevision diffSha commitName commitEmail prUrl prNumber error tokensIn tokensOut startedAt finishedAt credentialSource sandbox waitReason waitingForRoom peakMemoryBytes cpuCores diskGrowthBytes`;

/** A run as the task panel's Activity shows it. */
export const RUN_DETAIL_FIELDS = `${RUN_FIELDS} issueId summary model actualModel modelTurns toolCalls apiEquivalentUsd cacheReadTokens failureCategory additions deletions parentRunId createdAt decisions { kind answer probability marker used reader }`;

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

/** A page of a run's transcript after `afterSeq`; poll with `lastSeq` while `live`. */
export async function loadTranscript(runId: string, afterSeq: number): Promise<TranscriptPage> {
  const data = await gql<{ run: { transcript: TranscriptPage } | null }>(
    `query ($id: UUID!, $afterSeq: Int!) { run(id: $id) { transcript(afterSeq: $afterSeq) { entries { seq kind text tool input output toolId isError } lastSeq live } } }`,
    { id: runId, afterSeq },
  );
  return data.run?.transcript ?? { entries: [], lastSeq: afterSeq, live: false };
}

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

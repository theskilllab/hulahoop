/**
 * Invented content for the measuring check (see fixtures.ts), shaped to stress
 * the layout: a 120-character title, a parent with seven sub-tasks, one Inbox
 * item of each kind (question, Lumi ask, stopped, review, proposal), thirty
 * tasks so lists scroll, six pull requests, cost for three agents and a long
 * reply from Lumi. The long question, description, proposal and diff are in
 * details.ts.
 */
import { LONG_BODY, LONG_FROM_TITLE, LONG_PROPOSAL_BODY, LONG_QUESTION, LONG_REASON, pullRequestDetail } from "./details";
import type { Fixture } from "./fixtures";

const NOW = "2026-12-15T09:00:00Z";
const WORKSPACE = {
  id: "w-measure",
  name: "Northwind Studio",
  slug: "northwind",
  defaultPrefix: "NW",
  lumiHarness: null,
  lumiModel: null,
  timeZone: "Europe/Amsterdam",
};

const PROJECTS = [
  { id: "p-orchard", name: "Orchard", prefix: "ORC", color: "#5b6cf0", repos: [] },
  { id: "p-lantern", name: "Lantern billing and invoicing", prefix: "LAN", color: "#e0773c", repos: [] },
];

const AGENTS = [
  { id: "a-builder", name: "Builder", adapter: "claude", model: null, agentsMd: "", connector: null, skills: [] },
  { id: "a-reviewer", name: "Reviewer", adapter: "claude", model: null, agentsMd: "", connector: null, skills: [] },
  { id: "a-planner", name: "Planner", adapter: "codex", model: null, agentsMd: "", connector: null, skills: [] },
];

const LONG_TITLE =
  "Rework the quarterly statement export so that every currency column lines up with the totals row in the printed PDF";

const STATUSES = ["todo", "in_progress", "in_review", "backlog", "todo", "in_progress"] as const;

function task(number: number, overrides: Record<string, unknown> = {}) {
  const project = PROJECTS[number % 2];
  return {
    id: `t-${number}`,
    key: `${project.prefix}-${number}`,
    number,
    projectId: project.id,
    projectPrefix: project.prefix,
    milestoneId: null,
    title: number === 3 ? LONG_TITLE : `Tidy the ${["ledger", "orchard map", "invoice list", "crate labels"][number % 4]} view, part ${number}`,
    status: STATUSES[number % STATUSES.length],
    priority: ["low", "medium", "high", "urgent"][number % 4],
    dueDate: null,
    attempt: 1,
    runCount: number % 3,
    mergeRevision: null,
    pinnedCommentId: null,
    blockedBy: null,
    projectName: project.name,
    prUrl: null,
    prNumber: null,
    fileCount: 0,
    mergeAfter: null,
    mergeBefore: null,
    assignee: { type: "agent", id: AGENTS[number % 3].id, name: AGENTS[number % 3].name },
    moves: [],
    updatedAt: NOW,
    pinnedComment: null,
    lumiQuestion: null,
    stuckReason: null,
    waitsOnSubTasks: false,
    currentRun: null,
    parent: null,
    subTasks: [],
    ...overrides,
  };
}

const SUB_TASKS = Array.from({ length: 7 }, (_, index) => ({
  id: `t-sub-${index}`,
  key: `ORC-${40 + index}`,
  title: `Sub-task ${index + 1} of the orchard import`,
  status: ["done", "done", "in_progress", "todo", "todo", "blocked", "backlog"][index],
  assignee: null,
  currentRun: null,
}));

const QUESTION = {
  id: "c-question",
  author: "Builder",
  authorType: "agent",
  body: LONG_QUESTION,
  pinned: true,
  createdAt: NOW,
};

/** Hulahoop's note on a task it stopped, so the Inbox lists it as stopped rather than as a question. */
const STOPPED_NOTE = { ...QUESTION, id: "c-stopped", author: "Hulahoop", authorType: "server", body: LONG_QUESTION };

const LUMI_QUESTION = { id: "c-lumi", body: LONG_QUESTION, createdAt: NOW };

const STUCK_REASON = { text: "The build ran out of memory twice", quote: "error: could not compile `hulahoop-server` (signal: 9, SIGKILL)", reader: "Jev" };

const ISSUES = [
  task(1, { status: "blocked", pinnedCommentId: QUESTION.id, pinnedComment: QUESTION }),
  // In the board's first column, so its sub-task marker is on the screen to be measured.
  task(2, { title: "Import the orchard plots from the old spreadsheet", status: "backlog", subTasks: SUB_TASKS }),
  ...Array.from({ length: 28 }, (_, index) => task(index + 3)),
].map((issue) => {
  // One Inbox item of each kind: Lumi asks on task 6, Hulahoop stopped task 9.
  if (issue.id === "t-6") return { ...issue, lumiQuestion: LUMI_QUESTION };
  if (issue.id === "t-9") return { ...issue, status: "blocked", pinnedCommentId: STOPPED_NOTE.id, pinnedComment: STOPPED_NOTE, stuckReason: STUCK_REASON };
  return issue;
});

const PROPOSALS = [1, 2, 3].map((index) => ({
  id: `prop-${index}`,
  title: index === 2 ? LONG_TITLE : `Add a test for the ledger's rounding, case ${index}`,
  body: index === 2 ? LONG_PROPOSAL_BODY : "Found while reading the ledger code.",
  reason: index === 2 ? LONG_REASON : "The rounding is untested.",
  state: "open",
  createdAt: NOW,
  projectId: PROJECTS[0].id,
  proposedBy: "Reviewer",
  fromTask: { id: "t-5", key: "LAN-5", title: index === 2 ? LONG_FROM_TITLE : "Tidy the orchard map view, part 5" },
  task: null,
}));

const LUMI_MESSAGES = [
  { role: "user", body: "What is blocking the statement export?" },
  {
    role: "lumi",
    body: "Builder is waiting on one answer: which currency the statement shows. ".repeat(30),
  },
].map((message, index) => ({
  id: `m-${index}`,
  context: null,
  createdAt: NOW,
  askedBy: index === 0 ? "u-1" : null,
  reading: null,
  sources: [],
  artifactSources: [],
  actions: [],
  chips: [],
  skipped: [],
  routineId: null,
  title: null,
  createdRoutines: [],
  ...message,
}));

const PULL_REQUESTS = Array.from({ length: 6 }, (_, index) => ({
  id: `pr-${index}`,
  repoId: "r-orchard",
  repoName: "northwind/orchard-and-lantern-monorepo",
  number: 400 + index,
  title: index === 0 ? LONG_TITLE : `Tidy the crate labels view, part ${index}`,
  url: `https://example.invalid/pull/${400 + index}`,
  state: "OPEN",
  draft: false,
  merged: false,
  authorLogin: "northwind-builder",
  authorAvatarUrl: null,
  byAgent: true,
  headRef: `orc-${index}-tidy-the-crate-labels-view`,
  headSha: "0123456789abcdef",
  baseRef: "main",
  additions: 120,
  deletions: 14,
  changedFiles: 6,
  reviewState: (["REVIEW_REQUESTED", "APPROVED", "CHANGES_REQUESTED"] as const)[index % 3],
  changesRequested: index % 3 === 2,
  reviewRequestedFromMe: index % 2 === 0,
  ciState: (["PASSING", "FAILING", "RUNNING"] as const)[index % 3],
  mergeable: "MERGEABLE",
  behindBy: 0,
  canRerunChecks: false,
  canUpdateBranch: false,
  upkeepBlockedReason: null,
  createdAt: NOW,
  updatedAt: NOW,
  mergedAt: null,
  issue: { id: `t-${index + 3}`, key: `ORC-${index + 3}`, title: "Tidy the ledger view", status: "in_review" },
  liveRun: null,
}));

function totals(scale: number) {
  return {
    runs: 40 * scale,
    succeeded: 34 * scale,
    failed: 4 * scale,
    cancelled: 2 * scale,
    tokensIn: 1_200_000 * scale,
    tokensOut: 180_000 * scale,
    cacheRead: 900_000 * scale,
    cacheWrite: 40_000 * scale,
    knownCostRuns: 40 * scale,
    equivalentUsd: 312.45 * scale,
    knownCashRuns: 40 * scale,
    cashUsd: 120.5 * scale,
    activeRuns: 1,
    activeMinutes: 340 * scale,
    knownTurnRuns: 40 * scale,
    turns: 900 * scale,
    knownToolRuns: 40 * scale,
    tools: 2400 * scale,
  };
}

function cohort(scale: number) {
  return {
    tasks: 18 * scale,
    runs: 30 * scale,
    failedRuns: 3 * scale,
    succeededRuns: 27 * scale,
    tokensIn: 900_000 * scale,
    tokensOut: 120_000 * scale,
    activeRuns: 0,
    activeMinutes: 200 * scale,
    knownCostRuns: 30 * scale,
    equivalentUsd: 240.1 * scale,
    knownTurnRuns: 30 * scale,
    turns: 600 * scale,
    knownToolRuns: 30 * scale,
    tools: 1500 * scale,
  };
}

const COST_REPORT = {
  period: "30d",
  start: "2026-11-15T00:00:00Z",
  end: NOW,
  priorStart: "2026-10-16T00:00:00Z",
  current: totals(1),
  previous: totals(0.8),
  tasks: cohort(1),
  priorTasks: cohort(0.7),
  modelTasks: [{ ...cohort(1), label: "a-model-with-a-rather-long-name" }],
  pairs: AGENTS.map((agent) => ({ agentId: agent.id, model: "a-model-with-a-rather-long-name" })),
  month: totals(0.6),
  planUsage: [],
  monthElapsedDays: 15,
  monthTotalDays: 31,
  unsuccessfulTasks: 2,
  daily: Array.from({ length: 30 }, (_, day) => ({ ...totals(0.03), label: `2026-11-${String(day + 1).padStart(2, "0")}` })),
  dailyModels: [],
  agents: AGENTS.map((agent, index) => ({ ...totals(index + 1), label: agent.name })),
  models: [{ ...totals(1), label: "a-model-with-a-rather-long-name" }],
  failureReasons: [{ ...totals(0.1), label: "The build ran out of memory" }],
  failures: [],
  settings: { apiBudgetUsd: 500, successTargetPercent: 85 },
  plans: [],
};

const MEMORIES = [
  {
    id: "mem-1",
    kind: "preference",
    title: "Likes short summaries",
    body: "Prefers a summary of three lines at most, with the decision first.",
    author: "Lumi",
    updatedAt: NOW,
    privateTo: "u-1",
  },
];

const STATS = { runs: 2, failedRuns: 0, turns: 40, toolCalls: 90, tokens: 300_000, apiEquivalentUsd: 4.2, activeMinutes: 25 };

/** A task as its page loads it, from the list's summary. */
function issueDetail(variables: Record<string, unknown>) {
  const summary = ISSUES.find((issue) => issue.id === variables.id);
  if (!summary) return null;
  return {
    ...summary,
    body: LONG_BODY,
    pullRequest: null,
    parent: null,
    ready: false,
    proposedFrom: null,
    stats: STATS,
    effort: { total: STATS, tasks: [] },
    runs: [],
    subTaskRuns: [],
    lumiActions: [],
    reviews: [],
    comments: summary.pinnedComment ? [{ ...(summary.pinnedComment as Record<string, unknown>), runId: null, answersCommentId: null, repliesToCommentId: null, mentions: [] }] : [],
    turnNumber: 1,
    turnLimit: null,
    nextAgent: null,
    runsSinceCap: 0,
    runsExcludedFromCap: 0,
    runLimit: null,
  };
}

/** A pull request's detail, found by its repository and number. */
function pullRequest(variables: Record<string, unknown>) {
  const row = PULL_REQUESTS.find((pr) => pr.repoId === variables.repoId && pr.number === variables.number);
  return row ? pullRequestDetail(row) : null;
}

/** Every top-level field the measured screens ask for. */
export const FIXTURES: Record<string, Fixture> = {
  __schema: null,
  workspaces: [WORKSPACE],
  projects: PROJECTS,
  agents: AGENTS,
  issues: ISSUES,
  issue: issueDetail,
  doneIssueCount: 12,
  milestones: [],
  artifacts: [],
  workflow: null,
  skills: [],
  recentRuns: [],
  openPullRequestCount: 6,
  routines: [],
  runnerCapacity: null,
  taskProposals: PROPOSALS,
  lumiMessages: LUMI_MESSAGES,
  pullRequests: PULL_REQUESTS,
  pullRequest,
  pullRequestsSyncedAt: NOW,
  pullRequestSyncProblems: [],
  githubAccount: null,
  connections: [],
  models: [],
  costReport: COST_REPORT,
  memories: MEMORIES,
  me: { id: "u-1", name: "Reza Northwind", email: "reza@northwind.example", role: "owner" },
  workspaceMembers: [
    { userId: "u-1", name: "Reza Northwind", email: "reza@northwind.example", role: "owner" },
    { userId: "u-2", name: "Ada Lovelace", email: "ada@northwind.example", role: "member" },
    {
      userId: "u-3",
      name: "Maximiliane Eleonora von Hohenzollern-Sigmaringen",
      email: "maximiliane.eleonora.von.hohenzollern-sigmaringen@accounts.northwind.example",
      role: "member",
    },
  ],
  registration: "invite",
};

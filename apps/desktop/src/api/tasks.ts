import type { Effort } from "../effortRoll";
import type { LumiAction } from "../lumiApi";
import type { ProposalTask } from "../proposals";
import type { SendOnOffer } from "../sendOnApi";
import { gql } from "./core";
import type { IssuePullRequest } from "./pullRequests";
import { RUN_DETAIL_FIELDS, RUN_FIELDS } from "./runs";
import type { Review, Run } from "./runs";

/** The six columns of the board, plus the states a task can leave it through. */
export type IssueStatus =
  | "backlog"
  | "todo"
  | "in_progress"
  | "in_review"
  | "blocked"
  | "done"
  | "cancelled";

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

export async function loadWorkspaceIssues(workspaceId: string, includeDone = false): Promise<IssueSummary[]> {
  return loadBoard(workspaceId, includeDone);
}

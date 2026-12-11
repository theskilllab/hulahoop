/**
 * The menu bar status on macOS. The page builds a summary of what runs, what
 * waits on a person and the month's spend; the shell (src-tauri/src/tray/)
 * only draws it. A click on a row comes back as a `hulahoop:menu` event with a
 * `status.` id, which `statusTarget` turns into where it leads.
 */
import { invoke, type Agent, type CostReport, type IssueSummary, type Milestone, type RecentRun } from "./api";
import { money, monthSpend } from "./costMonth";
import { inboxItems, type InboxKind } from "./inbox";
import { hasShell } from "./menu";
import { daysUntilDue } from "./milestoneDue";

/** One menu row. */
export interface StatusRow {
  /** The menu id a click sends back; null draws a greyed-out row. */
  id: string | null;
  label: string;
}

/** What the shell draws: the icon's shape, its tooltip, and the menu's sections. */
export interface StatusSummary {
  state: "idle" | "running" | "waiting";
  /** Tooltip and accessibility label. */
  label: string;
  /** Drawn top to bottom, a separator after each. */
  sections: { heading: string; rows: StatusRow[] }[];
}

/** What the summary is built from: the workspace on screen and the month's cost report. */
export interface StatusInput {
  issues: IssueSummary[];
  runs: RecentRun[];
  agents: Agent[];
  milestones: Milestone[];
  report: CostReport | null;
  today: Date;
}

/** Where a status row leads. */
export type StatusTarget =
  | { kind: "new_task" }
  | { kind: "lumi" }
  | { kind: "view"; name: "agents" | "inbox" | "cost" | "milestones" }
  | { kind: "issue"; id: string }
  | { kind: "agent"; id: string };

/** The summary without a workspace on screen: the menu shows only its actions. */
export const DISCONNECTED_STATUS: StatusSummary = { state: "idle", label: "Hulahoop: not connected", sections: [] };

const SHOWN_ROWS = 3;
/** A plan this close to its allowance is worth a glance. */
const PLAN_WARN_PERCENT = 85;
const WAITING_WORDS: Record<InboxKind, string> = {
  question: "needs an answer",
  ask: "Lumi asks",
  stopped: "stopped",
  review: "waiting for you",
};

/** The first three rows, then `N more` leading to `moreId`, or the greyed-out `empty` row. */
function topRows(rows: StatusRow[], moreId: string, empty: string): StatusRow[] {
  if (rows.length === 0) return [{ id: null, label: empty }];
  const shown = rows.slice(0, SHOWN_ROWS);
  if (rows.length > SHOWN_ROWS) shown.push({ id: moreId, label: `${rows.length - SHOWN_ROWS} more` });
  return shown;
}

const startedAt = (run: RecentRun) => (run.startedAt ? Date.parse(run.startedAt) : 0);

function runningRuns(runs: RecentRun[]): RecentRun[] {
  return runs
    .filter((run) => run.status === "running")
    .sort((a, b) => startedAt(b) - startedAt(a) || a.id.localeCompare(b.id));
}

function runRows(running: RecentRun[], issues: IssueSummary[], agents: Agent[]): StatusRow[] {
  return running.map((run) => {
    const key = issues.find((issue) => issue.id === run.issueId)?.key ?? "Task";
    const name = agents.find((agent) => agent.id === run.agentId)?.name ?? "Agent";
    return { id: `status.agent:${run.agentId}`, label: `${key} · ${name} · Working` };
  });
}

function stateLabel(waiting: number, running: number): Pick<StatusSummary, "state" | "label"> {
  if (waiting > 0) {
    const also = running > 0 ? `, ${running} running` : "";
    return { state: "waiting", label: `Hulahoop: ${waiting} waiting on you${also}` };
  }
  if (running > 0) return { state: "running", label: `Hulahoop: ${running} running` };
  return { state: "idle", label: "Hulahoop: nothing running" };
}

function spendRows(report: CostReport, milestones: Milestone[], today: Date): StatusRow[] {
  const month = monthSpend(report);
  const overPace = month.budget !== null && month.projected !== null && month.projected > month.budget;
  const ofBudget = month.budget === null ? "" : ` of ${money(month.budget)}${overPace ? ", over pace" : ""}`;
  const rows: StatusRow[] = [{ id: "status.go.cost", label: `API spend this month: ${money(month.spent)}${ofBudget}` }];
  for (const plan of month.plans) {
    if (!plan.allowanceTokens) continue;
    const percent = Math.round((plan.usedTokens / plan.allowanceTokens) * 100);
    if (percent >= PLAN_WARN_PERCENT) rows.push({ id: "status.go.cost", label: `${plan.label}: ${percent}% of allowance` });
  }
  const overdue = milestones.filter(
    (milestone) => milestone.status === "open" && (daysUntilDue(milestone.targetDate, today) ?? 0) < 0,
  ).length;
  if (overdue > 0) rows.push({ id: "status.go.milestones", label: `Overdue milestones: ${overdue}` });
  return rows;
}

/** The status the menu bar shows for the workspace on screen. */
export function statusSummary({ issues, runs, agents, milestones, report, today }: StatusInput): StatusSummary {
  const running = runningRuns(runs);
  const waiting = inboxItems(issues);
  const waitingRows = waiting.map((item) => ({
    id: `status.task:${item.issue.id}`,
    label: `${item.issue.key} · ${WAITING_WORDS[item.kind]}`,
  }));
  const sections: StatusSummary["sections"] = [
    { heading: `Running · ${running.length}`, rows: topRows(runRows(running, issues, agents), "status.go.agents", "Nothing running") },
    { heading: `Waiting on you · ${waiting.length}`, rows: topRows(waitingRows, "status.go.inbox", "All clear") },
  ];
  if (report) sections.push({ heading: "Spend", rows: spendRows(report, milestones, today) });
  return { ...stateLabel(waiting.length, running.length), sections };
}

const VIEW_TARGETS = ["agents", "inbox", "cost", "milestones"] as const;

/** Where a `status.` menu id leads, or null when it is not one the page acts on. */
export function statusTarget(id: string): StatusTarget | null {
  if (id === "status.new_task") return { kind: "new_task" };
  if (id === "status.lumi") return { kind: "lumi" };
  const view = VIEW_TARGETS.find((name) => id === `status.go.${name}`);
  if (view) return { kind: "view", name: view };
  if (id.startsWith("status.task:")) return { kind: "issue", id: id.slice("status.task:".length) };
  if (id.startsWith("status.agent:")) return { kind: "agent", id: id.slice("status.agent:".length) };
  return null;
}

let lastSent: string | null = null;

/** Forgets the last summary sent, so the next one is sent whatever it holds. For tests. */
export function forgetSentStatus(): void {
  lastSent = null;
}

/** Hands the shell a summary unless it equals the last one sent. Without a shell it does nothing. */
export function syncStatusMenu(summary: StatusSummary): void {
  if (!hasShell()) return;
  const json = JSON.stringify(summary);
  if (json === lastSent) return;
  lastSent = json;
  // An older shell without the command must not break the page; the next summary tries again.
  invoke("set_status", { summary }).catch(() => {
    if (lastSent === json) lastSent = null;
  });
}

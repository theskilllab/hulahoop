import type { IssueSummary, SubTaskSummary } from "./api";

/** Whether the board shows parents only (sub-tasks behind their parent's marker) or every task. */
export type SubTaskMode = "parents" | "flat";

/** Where the Tasks screen remembers the Parents | Flat choice. */
export const SUBS_KEY = "hulahoop.tasks.subs";

/** The remembered mode; anything but `flat` is Parents, the default. */
export function readMode(): SubTaskMode {
  return localStorage.getItem(SUBS_KEY) === "flat" ? "flat" : "parents";
}

/** Whether any loaded task is a parent or a sub-task. Without one, Parents and
 *  Flat would draw the same tasks, so the switch is not worth showing. */
export function hasSubTasks(issues: IssueSummary[]): boolean {
  return issues.some((issue) => Boolean(issue.parent) || Boolean(issue.subTasks?.length));
}

/** How a parent's sub-tasks are doing, as its marker draws it. */
export interface SubTaskRoll {
  total: number;
  done: number;
  blocked: number;
  review: number;
  /** Sub-tasks an agent is working on right now. */
  live: number;
}

/** Counts the sub-tasks by what the marker signals. */
export function rollUp(subTasks: SubTaskSummary[]): SubTaskRoll {
  const count = (test: (sub: SubTaskSummary) => boolean) => subTasks.filter(test).length;
  return {
    total: subTasks.length,
    done: count((sub) => sub.status === "done"),
    blocked: count((sub) => sub.status === "blocked"),
    review: count((sub) => sub.status === "in_review"),
    live: count((sub) => sub.currentRun?.status === "running"),
  };
}

/** The blocked sub-tasks, in the parent's order: what the marker's tooltip, the
 *  panel's chip and the "Waiting on its sub-tasks" card name. */
export function blockedSubTasks(issue: { subTasks?: SubTaskSummary[] }): SubTaskSummary[] {
  return (issue.subTasks ?? []).filter((sub) => sub.status === "blocked");
}

/** Up to this many sub-tasks the marker's bar draws one tick each; above it the
 *  ticks would be thinner than they are tall, so the bar is divided by runs. */
export const TICKS_MAX = 12;

/** One stretch of the marker's bar: a status and how many sub-tasks it stands for. */
export interface BarPart {
  status: string;
  count: number;
}

/** The parts of the marker's bar, in the sub-tasks' order: one per sub-task up to
 *  `TICKS_MAX`, and above it one per run of neighbouring sub-tasks with the same
 *  status, so the bar keeps one width whatever the number. */
export function barParts(subTasks: SubTaskSummary[]): BarPart[] {
  if (subTasks.length <= TICKS_MAX) return subTasks.map((sub) => ({ status: sub.status, count: 1 }));
  const parts: BarPart[] = [];
  for (const sub of subTasks) {
    const last = parts[parts.length - 1];
    if (last?.status === sub.status) last.count += 1;
    else parts.push({ status: sub.status, count: 1 });
  }
  return parts;
}

/** One line of the marker's menu: `KEY · Status · Assignee · Title`. */
export function menuLine(sub: SubTaskSummary, statusTitle: (status: string) => string): string {
  return `${menuLead(sub, statusTitle)} · ${sub.title}`;
}

/** The part of a menu line before the title: `KEY · Status · Assignee`. */
export function menuLead(sub: SubTaskSummary, statusTitle: (status: string) => string): string {
  return `${sub.key} · ${statusTitle(sub.status)} · ${sub.assignee?.name ?? "Unassigned"}`;
}

/** Puts focus in the open panel's field for adding sub-tasks, once it has drawn.
 *  The panel marks that field with `data-sub-task-add`; without one, nothing happens. */
export function focusSubTaskAdd(): void {
  requestAnimationFrame(() => document.querySelector<HTMLElement>("[data-sub-task-add]")?.focus());
}

/** The tasks Parents draws: those whose parent is not among `issues`. A sub-task
 *  whose parent is missing (done and not loaded, or filtered out) stays as its own
 *  card, so no open task is hidden. */
export function topLevelOf(issues: IssueSummary[]): IssueSummary[] {
  const ids = new Set(issues.map((issue) => issue.id));
  return issues.filter((issue) => !issue.parent || !ids.has(issue.parent.id));
}

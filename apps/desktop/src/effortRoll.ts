import { useState } from "react";
import type { Issue, IssueStats, Run } from "./api";

/** One task's own effort: the task, and what its own runs took. */
export interface TaskEffort {
  issue: { id: string; key: string; title: string; status: string };
  stats: IssueStats;
}

/** A task's effort with its sub-tasks': the task's own row first, then one
 *  per sub-task in order, and the total the server added up from them. */
export interface Effort {
  total: IssueStats;
  tasks: TaskEffort[];
}

/** With sub-tasks (`all`) or This task only (`this`). */
export type RollMode = "all" | "this";

type Rolled = Pick<Issue, "subTasks" | "effort">;

/** Whether the task has sub-tasks whose effort can be rolled into its own. */
export function hasRoll(issue: Rolled): boolean {
  return Boolean(issue.subTasks?.length && issue.effort);
}

/** Whether the task or any of its sub-tasks has a run: only then is there a roll-up to show. */
export function familyRan(issue: Rolled): boolean {
  return hasRoll(issue) && (issue.effort?.total.runs ?? 0) > 0;
}

function rolled(issue: Rolled, mode: RollMode): boolean {
  return mode === "all" && hasRoll(issue);
}

/** The switch's setting for the open task. It is not stored: every task
 *  starts on With sub-tasks, including when the panel moves to another one. */
export function useRollMode(issueId: string): [RollMode, (mode: RollMode) => void] {
  const [chosen, setChosen] = useState<{ issueId: string; mode: RollMode } | null>(null);
  const mode = chosen?.issueId === issueId ? chosen.mode : "all";
  return [mode, (next) => setChosen({ issueId, mode: next })];
}

/** The figures the effort strip shows. */
export function shownStats(issue: Pick<Issue, "subTasks" | "effort" | "stats">, mode: RollMode): IssueStats | undefined {
  return rolled(issue, mode) ? issue.effort?.total : issue.stats;
}

/** The runs the Activity stream shows. */
export function shownRuns(issue: Pick<Issue, "subTasks" | "effort" | "runs" | "subTaskRuns">, mode: RollMode): Run[] {
  return rolled(issue, mode) ? [...issue.runs, ...(issue.subTaskRuns ?? [])] : issue.runs;
}

/** The sub-task a run belongs to, or null for the task's own run. */
export function taskOfRun(issue: Pick<Issue, "id" | "effort">, run: Run): TaskEffort["issue"] | null {
  if (!run.issueId || run.issueId === issue.id) return null;
  return issue.effort?.tasks.find((row) => row.issue.id === run.issueId)?.issue ?? null;
}

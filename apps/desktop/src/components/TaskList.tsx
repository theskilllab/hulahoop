import { useState, type MouseEvent } from "react";
import type { IssueSummary, Milestone } from "../api";
import { useRunnerOnline } from "../runnerCapacity";
import type { Column } from "./TaskBoard";
import SubTaskMarker from "./SubTaskMarker";
import type { OnSubTasks } from "./TaskCard";
import { Avatar, PriorityIcon, RunDot, StatusIcon, priorityLabel, shownPriority } from "./TaskBits";

export type TaskSortKey = "status" | "priority" | "milestone";
export type TaskSort = { key: TaskSortKey; dir: "asc" | "desc" };

const SORT_STORAGE = "hulahoop.tasks.sort";
const DEFAULT_SORT: TaskSort = { key: "status", dir: "asc" };
const SORT_KEYS: TaskSortKey[] = ["status", "priority", "milestone"];
const PRIORITY_RANK: Record<string, number> = { urgent: 0, high: 1, medium: 2, low: 3 };

/**
 * The tasks in `sort` order, as a new array. `desc` reverses only the chosen key;
 * ties go by the workflow's column order, then newest first. Tasks without a
 * milestone that resolves come last in both directions.
 */
export function sortTasks(issues: IssueSummary[], sort: TaskSort, columns: Column[], milestones: Milestone[]): IssueSummary[] {
  const order = new Map(columns.map((column, index) => [column.status as string, index]));
  const titles = new Map(milestones.map((milestone) => [milestone.id, milestone.title]));
  const statusRank = (issue: IssueSummary) => order.get(issue.status) ?? 99;
  const sign = sort.dir === "asc" ? 1 : -1;
  const primary = (a: IssueSummary, b: IssueSummary) => {
    if (sort.key === "status") return sign * (statusRank(a) - statusRank(b));
    if (sort.key === "priority") return sign * (priorityRank(shownPriority(a)) - priorityRank(shownPriority(b)));
    const left = a.milestoneId ? titles.get(a.milestoneId) : undefined;
    const right = b.milestoneId ? titles.get(b.milestoneId) : undefined;
    if (left === undefined || right === undefined) return (left === undefined ? 1 : 0) - (right === undefined ? 1 : 0);
    return sign * left.localeCompare(right, undefined, { sensitivity: "base" });
  };
  return [...issues].sort((a, b) => primary(a, b) || statusRank(a) - statusRank(b) || b.number - a.number);
}

function priorityRank(priority: string) {
  return PRIORITY_RANK[priority] ?? PRIORITY_RANK.medium;
}

function readSort(): TaskSort {
  const [key, dir] = (localStorage.getItem(SORT_STORAGE) ?? "").split(":");
  if (!SORT_KEYS.includes(key as TaskSortKey) || (dir !== "asc" && dir !== "desc")) return DEFAULT_SORT;
  return { key: key as TaskSortKey, dir };
}

/** A column header that sorts the list; the active one carries the direction. */
function SortHeader({ column, label, sort, onSort }: { column: TaskSortKey; label: string; sort: TaskSort; onSort: (key: TaskSortKey) => void }) {
  const active = sort.key === column;
  return (
    <button
      type="button"
      className="task-sort"
      aria-label={`Sort by ${label.toLowerCase()}`}
      aria-pressed={active}
      title={active ? (sort.dir === "asc" ? "Sorted ascending" : "Sorted descending") : undefined}
      onClick={() => onSort(column)}
    >
      {label}
      {active ? <span aria-hidden="true">{sort.dir === "asc" ? "↑" : "↓"}</span> : null}
    </button>
  );
}

/**
 * Every task in one table, sorted by status, priority or milestone from the
 * column headers (the choice is remembered). Each row is a button that opens the
 * task, so the rows are list items rather than table rows (a `row` role would
 * take the button's semantics away).
 */
export default function TaskList({
  issues,
  columns,
  milestones,
  selectedId,
  onOpen,
  onMenu,
  onSubTasks,
}: {
  issues: IssueSummary[];
  columns: Column[];
  milestones: Milestone[];
  selectedId: string | null;
  onOpen: (id: string) => void;
  onMenu: (issue: IssueSummary, event: MouseEvent<HTMLElement>) => void;
  /** Opens a parent's sub-tasks from the marker on its row. */
  onSubTasks?: OnSubTasks;
}) {
  const title = new Map(columns.map((column) => [column.status as string, column.title]));
  const milestoneTitle = new Map(milestones.map((milestone) => [milestone.id, milestone.title]));
  const runnerOnline = useRunnerOnline();
  const [sort, setSort] = useState(readSort);
  const rows = sortTasks(issues, sort, columns, milestones);

  const onSort = (key: TaskSortKey) => {
    const next: TaskSort = { key, dir: sort.key === key && sort.dir === "asc" ? "desc" : "asc" };
    setSort(next);
    localStorage.setItem(SORT_STORAGE, `${next.key}:${next.dir}`);
  };

  if (rows.length === 0) {
    return (
      <div className="empty">
        <strong>No tasks here</strong>
        <span>Create one with New task, or switch to All to see finished work.</span>
      </div>
    );
  }

  return (
    <div className="task-list">
      <div className="task-list-head">
        <span>ID</span>
        <span>Title</span>
        <SortHeader column="status" label="Status" sort={sort} onSort={onSort} />
        <SortHeader column="priority" label="Priority" sort={sort} onSort={onSort} />
        <span>Assignee</span>
        <SortHeader column="milestone" label="Milestone" sort={sort} onSort={onSort} />
      </div>
      <div role="list" aria-label="Tasks">
        {rows.map((issue) => (
          <div role="listitem" key={issue.id}>
            <button
              type="button"
              className="task-row"
              aria-current={issue.id === selectedId ? "true" : undefined}
              data-issue-id={issue.id}
              data-panel-opener=""
              onClick={() => onOpen(issue.id)}
              onContextMenu={(event) => {
                event.preventDefault();
                onMenu(issue, event);
              }}
            >
              <span className="task-key">{issue.key}</span>
              <span className="task-row-title">
                <span className="truncate">{issue.title}</span>
                {onSubTasks ? <SubTaskMarker issue={issue} onOpen={onSubTasks} /> : null}
                <RunDot run={issue.currentRun} runnerOnline={runnerOnline} />
              </span>
              <span className="task-row-status">
                <StatusIcon status={issue.status} />
                {title.get(issue.status) ?? issue.status.replace(/_/g, " ")}
              </span>
              <span className="task-row-prio">
                <PriorityIcon priority={shownPriority(issue)} />
                {priorityLabel(shownPriority(issue))}
              </span>
              <span className="task-row-who">
                {issue.assignee ? (
                  <>
                    <Avatar name={issue.assignee.name} kind={issue.assignee.type === "agent" ? "agent" : "human"} size="sm" />
                    <span className="truncate">{issue.assignee.name}</span>
                  </>
                ) : (
                  <span className="dim">Unassigned</span>
                )}
              </span>
              <MilestoneCell title={issue.milestoneId ? milestoneTitle.get(issue.milestoneId) : undefined} />
            </button>
          </div>
        ))}
      </div>
    </div>
  );
}

/** The milestone's title, or an empty cell when the task has none. */
function MilestoneCell({ title }: { title: string | undefined }) {
  if (!title) return <span />;
  return (
    <span className="truncate" title={title}>
      {title}
    </span>
  );
}

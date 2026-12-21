import type { DragEvent, MouseEvent } from "react";
import type { IssueSummary } from "../api";
import Icon from "../Icon";
import { useRunnerOnline } from "../runnerCapacity";
import { useDevice } from "../useDevice";
import SubTaskMarker from "./SubTaskMarker";
import { Avatar, PriorityIcon, RunDot, fmtDue, isOverdue, shownPriority } from "./TaskBits";

/** The MIME type a dragged card carries, so a column only accepts tasks. */
export const TASK_DRAG_TYPE = "application/x-hulahoop-task";

/** Where a split task stands in its merge order: what must merge first, or
 *  else what waits for it. Nothing for a task with neither. */
function MergeOrder({ issue }: { issue: IssueSummary }) {
  const after = issue.mergeAfter ?? [];
  const before = issue.mergeBefore ?? [];
  if (after.length) {
    const keys = after.join(", ");
    return (
      <span className="task-order" title={`Merge ${keys} first`}>
        · after {keys}
      </span>
    );
  }
  if (before.length) {
    const keys = before.join(", ");
    return (
      <span className="task-order" title={`Merge this before ${keys}`}>
        · before {keys}
      </span>
    );
  }
  return null;
}

/** Opens the list of a parent's sub-tasks under its marker. */
export type OnSubTasks = (issue: IssueSummary, anchor: HTMLElement) => void;

/** The meta line every task row shares: key, PR, files, sub-tasks, live run, priority,
 *  due, assignee. The sub-task marker is drawn only where `onSubTasks` can open it. */
export function TaskMeta({ issue, withKey = true, onSubTasks }: { issue: IssueSummary; withKey?: boolean; onSubTasks?: OnSubTasks }) {
  const runnerOnline = useRunnerOnline();
  return (
    <span className="task-meta">
      {withKey ? <span className="task-key">{issue.key}</span> : null}
      {issue.status === "cancelled" ? <span className="task-cancelled">Cancelled</span> : null}
      {issue.prNumber ? <span className="task-pr" title={`Pull request #${issue.prNumber}`}>· PR #{issue.prNumber}</span> : null}
      <MergeOrder issue={issue} />
      {onSubTasks ? <SubTaskMarker issue={issue} onOpen={onSubTasks} /> : null}
      {issue.fileCount ? (
        <span className="task-files" title={`${issue.fileCount} attached file${issue.fileCount === 1 ? "" : "s"}`}>
          <Icon name="clip" size={11} />
          {issue.fileCount}
        </span>
      ) : null}
      <span className="spacer" />
      <RunDot run={issue.currentRun} runnerOnline={runnerOnline} />
      <PriorityIcon priority={shownPriority(issue)} />
      {issue.dueDate ? (
        <span className={isOverdue(issue.dueDate) ? "task-due overdue" : "task-due"} title={`Due ${issue.dueDate}`}>
          {fmtDue(issue.dueDate)}
        </span>
      ) : null}
      {issue.assignee ? (
        <span title={`Assigned to ${issue.assignee.name}`}>
          <Avatar name={issue.assignee.name} kind={issue.assignee.type === "agent" ? "agent" : "human"} size="sm" />
        </span>
      ) : null}
    </span>
  );
}

/** One task on the board: a button that opens it, drags to another column and
 *  answers a right click with the task's menu. */
export default function TaskCard({
  issue,
  selected,
  dragging,
  onOpen,
  onMenu,
  onDragStart,
  onDragEnd,
  onSubTasks,
}: {
  issue: IssueSummary;
  selected: boolean;
  dragging: boolean;
  onOpen: (id: string) => void;
  onMenu: (issue: IssueSummary, event: MouseEvent<HTMLElement>) => void;
  onDragStart: (issue: IssueSummary) => void;
  onDragEnd: () => void;
  onSubTasks?: OnSubTasks;
}) {
  const tablet = useDevice() === "tablet";
  return (
    <button
      type="button"
      className={`task-card${dragging ? " dragging" : ""}`}
      aria-current={selected ? "true" : undefined}
      data-issue-id={issue.id}
      data-panel-opener=""
      // A drag started by a touch is not dependable in the iOS web view; the Status field moves the task.
      draggable={!tablet}
      onClick={() => onOpen(issue.id)}
      onContextMenu={(event) => {
        event.preventDefault();
        onMenu(issue, event);
      }}
      onDragStart={(event: DragEvent<HTMLButtonElement>) => {
        event.dataTransfer.setData(TASK_DRAG_TYPE, issue.id);
        event.dataTransfer.effectAllowed = "move";
        onDragStart(issue);
      }}
      onDragEnd={onDragEnd}
    >
      <span className="card-title">{issue.title}</span>
      <TaskMeta issue={issue} onSubTasks={onSubTasks} />
    </button>
  );
}

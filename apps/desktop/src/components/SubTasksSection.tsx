import { useEffect, useRef, useState, type DragEvent, type KeyboardEvent } from "react";
import type { Issue, IssueSummary, Project, SubTaskSummary } from "../api";
import Icon from "../Icon";
import { detachSubTask, linkSubTask, reorderSubTasks } from "../subTaskApi";
import { errorText, moveTo, undoThen } from "../subTaskPanel";
import { rollUp } from "../subTasks";
import { useDevice } from "../useDevice";
import ContextMenu, { type MenuItem } from "./ContextMenu";
import SubTaskAdd from "./SubTaskAdd";
import SubTaskBlocked from "./SubTaskBlocked";
import { Avatar, PriorityIcon, StatusIcon } from "./TaskBits";
import type { Column } from "./TaskBoard";
import "./SubTasksSection.css";

/** The drag's own type, so a row never accepts files or a board card. */
const MIME = "application/x-hulahoop-sub-task";

type Props = {
  /** The parent whose sub-tasks are listed. */
  issue: Issue;
  /** The app's flat task list, for the add-or-link field. */
  issues: IssueSummary[];
  columns: Column[];
  projects?: Project[];
  onOpen: (id: string) => void;
  onChanged: () => void | Promise<void>;
  onSaved: (message: string, undo?: () => void) => void;
  onError: (message: string) => void;
};

type Mark = { id: string; after: boolean };

/** Whether the pointer is below the middle of the row it is over. */
const below = (event: DragEvent<HTMLElement>) => {
  const box = event.currentTarget.getBoundingClientRect();
  return event.clientY > box.top + box.height / 2;
};

/** The sub-tasks in the order to draw: `order` while a reorder is on its way, else the server's. */
function inOrder(subTasks: SubTaskSummary[], order: string[] | null): SubTaskSummary[] {
  if (!order) return subTasks;
  const byId = new Map(subTasks.map((sub) => [sub.id, sub]));
  const placed = order.flatMap((id) => byId.get(id) ?? []);
  return [...placed, ...subTasks.filter((sub) => !order.includes(sub.id))];
}

/**
 * A parent's Sub-tasks section: progress, one row per sub-task in order, and the
 * field that adds or links one. A row reorders by drag, by Alt+arrows and from
 * its right-click menu; the whole new order goes to the server each time.
 */
export default function SubTasksSection({ issue, issues, columns, projects, onOpen, onChanged, onSaved, onError }: Props) {
  const [order, setOrder] = useState<string[] | null>(null);
  const [menu, setMenu] = useState<{ x: number; y: number; sub: SubTaskSummary } | null>(null);
  const [dragging, setDragging] = useState<string | null>(null);
  const [mark, setMark] = useState<Mark | null>(null);
  const refocus = useRef<string | null>(null);
  const list = useRef<HTMLDivElement>(null);
  const tablet = useDevice() === "tablet";

  const subs = inOrder(issue.subTasks ?? [], order);
  const ids = subs.map((sub) => sub.id);
  const roll = rollUp(subs);
  const pct = roll.total ? Math.round((roll.done / roll.total) * 100) : 0;
  const statusTitle = (status: string) => columns.find((column) => column.status === status)?.title ?? status.replace(/_/g, " ");
  const mainButton = (id: string) => list.current?.querySelector<HTMLElement>(`.mt-row[data-sub="${id}"] .mt-main`) ?? null;

  // React moves the rows in the DOM to the new order, which can take focus off the moved one.
  useEffect(() => {
    if (!refocus.current) return;
    mainButton(refocus.current)?.focus();
    refocus.current = null;
  });

  const reorder = (next: string[]) => {
    setOrder(next);
    reorderSubTasks(issue.id, next)
      .then(() => onChanged())
      .catch((cause) => onError(errorText(cause)))
      .finally(() => setOrder(null));
  };

  /** Moves a sub-task to place `to`; a move off either end does nothing. */
  const moveSub = (id: string, to: number, keepFocus: boolean) => {
    if (to < 0 || to >= ids.length || ids.indexOf(id) === to) return;
    if (keepFocus) refocus.current = id;
    reorder(moveTo(ids, id, to));
  };

  const detach = async (sub: SubTaskSummary) => {
    const before = ids;
    try {
      await detachSubTask(sub.id);
      await onChanged();
    } catch (cause) {
      onError(errorText(cause));
      return;
    }
    const putBack = async () => {
      await linkSubTask(issue.id, sub.id);
      await reorderSubTasks(issue.id, before);
    };
    onSaved(`${sub.key} is now a separate task`, undoThen(putBack, onChanged, onError));
  };

  const onRowKey = (event: KeyboardEvent<HTMLElement>, id: string) => {
    if (!event.altKey || (event.key !== "ArrowUp" && event.key !== "ArrowDown")) return;
    event.preventDefault();
    moveSub(id, ids.indexOf(id) + (event.key === "ArrowUp" ? -1 : 1), true);
  };

  const onDrop = (event: DragEvent<HTMLElement>, target: string) => {
    const dragged = event.dataTransfer.getData(MIME);
    setMark(null);
    setDragging(null);
    if (!dragged || dragged === target || !ids.includes(dragged)) return;
    event.preventDefault();
    const rest = ids.filter((id) => id !== dragged);
    moveSub(dragged, rest.indexOf(target) + (below(event) ? 1 : 0), false);
  };

  const onDragOver = (event: DragEvent<HTMLElement>, target: string) => {
    if (!dragging || !event.dataTransfer.types.includes(MIME)) return;
    event.preventDefault();
    event.dataTransfer.dropEffect = "move";
    const after = below(event);
    if (mark?.id !== target || mark.after !== after) setMark({ id: target, after });
  };

  const menuItems = (sub: SubTaskSummary): MenuItem[] => {
    const at = ids.indexOf(sub.id);
    return [
      { label: "Open", hint: "↵", onSelect: () => onOpen(sub.id) },
      { label: "Copy ID", onSelect: () => void navigator.clipboard?.writeText(sub.key).catch(() => onError("Could not copy")) },
      "separator",
      { label: "Move up", hint: "⌥↑", disabled: at === 0, onSelect: () => moveSub(sub.id, at - 1, true) },
      { label: "Move down", hint: "⌥↓", disabled: at === ids.length - 1, onSelect: () => moveSub(sub.id, at + 1, true) },
      { label: "Move to top", disabled: at === 0, onSelect: () => moveSub(sub.id, 0, true) },
      "separator",
      { label: `Detach from ${issue.key}`, onSelect: () => void detach(sub) },
    ];
  };

  const rowClass = (id: string) =>
    ["mt-row", "sub-row", tablet ? "no-grip" : "", dragging === id ? "drag" : "", mark?.id === id ? (mark.after ? "drop-a" : "drop-b") : ""].filter(Boolean).join(" ");

  return (
    <section className="tsec sub-section" aria-labelledby="sub-tasks-head">
      <div className="tsec-head">
        <h3 id="sub-tasks-head">
          Sub-tasks{roll.total ? <span className="dim"> · {roll.done} of {roll.total} done</span> : null}
        </h3>
        <SubTaskBlocked issue={issue} />
      </div>
      {roll.total ? (
        <>
          <div className="prog" role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={pct} aria-label="Sub-tasks done">
            <i style={{ width: `${pct}%` }} />
          </div>
          <div className="mt-list" ref={list}>
            {subs.map((sub) => (
              <div
                key={sub.id}
                className={rowClass(sub.id)}
                data-sub={sub.id}
                draggable={!tablet}
                title={tablet ? undefined : "Drag to reorder"}
                onKeyDown={(event) => onRowKey(event, sub.id)}
                onContextMenu={(event) => {
                  event.preventDefault();
                  setMenu({ x: event.clientX, y: event.clientY, sub });
                }}
                onDragStart={(event) => {
                  event.dataTransfer.setData(MIME, sub.id);
                  event.dataTransfer.effectAllowed = "move";
                  setDragging(sub.id);
                }}
                onDragEnter={(event) => onDragOver(event, sub.id)}
                onDragOver={(event) => onDragOver(event, sub.id)}
                onDragLeave={(event) => {
                  if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setMark(null);
                }}
                onDrop={(event) => onDrop(event, sub.id)}
                onDragEnd={() => {
                  setDragging(null);
                  setMark(null);
                }}
              >
                {tablet ? null : (
                  <span className="sub-grip" aria-hidden="true">
                    <Icon name="grip" size={12} />
                  </span>
                )}
                <SubTaskRow sub={sub} priority={issue.priority} statusTitle={statusTitle(sub.status)} onOpen={() => onOpen(sub.id)} />
                <button
                  type="button"
                  className="icon-btn"
                  aria-label={`Detach ${sub.key} from ${issue.key}`}
                  title={`Detach from ${issue.key}`}
                  onClick={() => void detach(sub)}
                >
                  <Icon name="close" size={12} />
                </button>
              </div>
            ))}
          </div>
        </>
      ) : (
        <p className="muted sub-empty">
          Split this into smaller tasks. Each one has its own status, assignee and agent runs, and its cost adds up here.
        </p>
      )}
      <div>
        <SubTaskAdd parent={issue} issues={issues} projects={projects} onChanged={onChanged} onSaved={onSaved} onError={onError} />
        <p className="muted sub-hint">Type a title to create one, or an ID or a few words to link a task you already have.</p>
      </div>
      {menu ? (
        <ContextMenu
          x={menu.x}
          y={menu.y}
          items={menuItems(menu.sub)}
          label={`${menu.sub.key} actions`}
          onClose={() => setMenu(null)}
          returnFocus={() => mainButton(menu.sub.id)}
        />
      ) : null}
    </section>
  );
}

/** A row's main button: everything about the sub-task at a glance; a click opens it.
 *  `priority` is the parent's, the one every sub-task ranks by. */
function SubTaskRow({
  sub,
  priority,
  statusTitle,
  onOpen,
}: {
  sub: SubTaskSummary;
  priority: string;
  statusTitle: string;
  onOpen: () => void;
}) {
  return (
    <button
      type="button"
      className="mt-main"
      aria-keyshortcuts="Alt+ArrowUp Alt+ArrowDown"
      aria-label={`Open ${sub.key}, ${sub.title}, ${statusTitle}. Option and arrow keys reorder it`}
      onClick={onOpen}
    >
      <StatusIcon status={sub.status} size={14} />
      <span className="mono muted sub-key">{sub.key}</span>
      <span className="truncate ss-fill">{sub.title}</span>
      {sub.currentRun?.status === "running" ? <span className="pulse sub-live" title="Agent is working" /> : null}
      <span className="muted sub-status">{statusTitle}</span>
      <PriorityIcon priority={priority} />
      {sub.assignee ? <Avatar name={sub.assignee.name} kind={sub.assignee.type === "agent" ? "agent" : "human"} size="sm" /> : null}
    </button>
  );
}

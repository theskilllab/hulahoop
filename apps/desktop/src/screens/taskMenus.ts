import type { IssueSummary } from "../api";
import type { MenuItem } from "../components/ContextMenu";
import { menuLead, rollUp } from "../subTasks";

/** The menu under a parent's marker: a heading with the count, a line per
 *  sub-task in their order that opens it, and the parent itself last. */
export function subTaskMenuItems(
  parent: IssueSummary,
  statusTitle: (status: string) => string,
  onOpen: (id: string) => void,
): MenuItem[] {
  const subs = parent.subTasks ?? [];
  const roll = rollUp(subs);
  return [
    { heading: `Sub-tasks of ${parent.key} · ${roll.done} of ${roll.total} done` },
    ...subs.map((sub) => ({
      lead: `${menuLead(sub, statusTitle)} · `,
      label: sub.title,
      title: sub.title,
      onSelect: () => onOpen(sub.id),
    })),
    "separator",
    { label: `Open ${parent.key}`, onSelect: () => onOpen(parent.id) },
  ];
}

/** The right-click entry for sub-tasks: a sub-task leads to its parent, any
 *  other task to its own panel's field for adding sub-tasks. */
export function subTaskEntry(issue: IssueSummary, onOpen: (id: string) => void, onAddSubTasks: (id: string) => void): MenuItem {
  const parent = issue.parent ?? null;
  if (parent) return { label: `Open parent ${parent.key}`, onSelect: () => onOpen(parent.id) };
  return { label: "Add or link sub-tasks…", onSelect: () => onAddSubTasks(issue.id) };
}

import type { KeyboardEvent, MouseEvent } from "react";
import type { IssueSummary } from "../api";
import Icon from "../Icon";
import { rollUp } from "../subTasks";
import { useDevice } from "../useDevice";
import "./SubTaskMarker.css";

const subTasks = (count: number) => `${count} sub-task${count === 1 ? "" : "s"}`;

/**
 * How a parent's sub-tasks are doing, on its card and row: done/total, one tick
 * per sub-task in their order coloured by status, and an icon of its own for a
 * blocked one, one in review and one an agent is working on. It sits inside the
 * card's button, so a click or Enter on it opens the list of sub-tasks and never
 * the parent. On a phone that list is a sheet, a dialog; elsewhere a menu.
 */
export default function SubTaskMarker({
  issue,
  onOpen,
}: {
  issue: IssueSummary;
  onOpen: (issue: IssueSummary, anchor: HTMLElement) => void;
}) {
  const phone = useDevice() === "phone";
  const subs = issue.subTasks ?? [];
  if (subs.length === 0) return null;
  const roll = rollUp(subs);
  const summary = `${roll.done} of ${subTasks(roll.total)} done`;

  const open = (event: MouseEvent<HTMLElement> | KeyboardEvent<HTMLElement>) => {
    event.stopPropagation();
    event.preventDefault();
    onOpen(issue, event.currentTarget);
  };

  return (
    <span
      className="submark"
      role="button"
      tabIndex={0}
      aria-haspopup={phone ? "dialog" : "menu"}
      aria-label={`${summary}. Show the list`}
      title={summary}
      onClick={open}
      onKeyDown={(event) => {
        if (event.key === "Enter" || event.key === " ") open(event);
      }}
    >
      <Icon name="subs" size={12} />
      <span className="sm-n">
        {roll.done}/{roll.total}
      </span>
      <span className="sm-bar" aria-hidden="true">
        {subs.map((sub) => (
          <i key={sub.id} className={sub.status} />
        ))}
      </span>
      {roll.blocked ? (
        <span className="sm-bad" role="img" aria-label={`${subTasks(roll.blocked)} blocked`} title={`${subTasks(roll.blocked)} blocked`}>
          <Icon name="alert" size={12} />
        </span>
      ) : null}
      {roll.review ? (
        <span className="sm-info" role="img" aria-label={`${subTasks(roll.review)} in review`} title={`${subTasks(roll.review)} in review`}>
          <Icon name="check" size={12} />
        </span>
      ) : null}
      {roll.live ? (
        <span className="pulse running-dot" aria-label="An agent is working on a sub-task" title="An agent is working on a sub-task" />
      ) : null}
    </span>
  );
}

import type { IssueSummary } from "../api";
import { useRunnerOnline } from "../runnerCapacity";
import Sheet from "./Sheet";
import { Avatar, RunDot, StatusIcon } from "./TaskBits";
import "./SubTaskSheet.css";

/**
 * A parent's sub-tasks as a sheet, the phone's form of the marker's menu: one
 * row per sub-task in their order, then the parent itself. Picking a row
 * closes the sheet before the task opens, so the task is not drawn under it.
 */
export default function SubTaskSheet({
  parent,
  statusTitle,
  onOpen,
  onClose,
}: {
  parent: IssueSummary;
  statusTitle: (status: string) => string;
  onOpen: (id: string) => void;
  onClose: () => void;
}) {
  const runnerOnline = useRunnerOnline();
  const pick = (id: string) => {
    onClose();
    onOpen(id);
  };
  return (
    <Sheet title={`${parent.key} sub-tasks`} onClose={onClose}>
      <ul className="sts-list">
        {(parent.subTasks ?? []).map((sub) => (
          <li key={sub.id}>
            <button type="button" className="sts-row" onClick={() => pick(sub.id)}>
              <StatusIcon status={sub.status} />
              <span className="sts-text">
                <span className="sts-title">{sub.title}</span>
                <span className="sts-meta">
                  {sub.key} · {statusTitle(sub.status)}
                </span>
              </span>
              <RunDot run={sub.currentRun} runnerOnline={runnerOnline} />
              {sub.assignee ? <Avatar name={sub.assignee.name} kind={sub.assignee.type === "agent" ? "agent" : "human"} size="sm" /> : null}
            </button>
          </li>
        ))}
        <li>
          <button type="button" className="sts-row sts-parent" onClick={() => pick(parent.id)}>
            Open {parent.key}
          </button>
        </li>
      </ul>
    </Sheet>
  );
}

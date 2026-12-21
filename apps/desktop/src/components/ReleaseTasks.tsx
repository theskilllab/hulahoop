import type { ReleaseTask } from "../releaseApi";
import { StatusIcon } from "./TaskBits";
import "./ReleaseTasks.css";

interface Props {
  tasks: ReleaseTask[];
  /** The ids of the unticked tasks. */
  leftOut: string[];
  onTick: (issueId: string) => void;
  disabled?: boolean;
}

/** The finished tasks a release's notes can hold, each with a tick that keeps it in. */
export default function ReleaseTasks({ tasks, leftOut, onTick, disabled = false }: Props) {
  if (tasks.length === 0) return <p className="dim rel-tasks-empty">No finished tasks since the last release.</p>;
  const ticked = tasks.filter((task) => !leftOut.includes(task.issueId)).length;
  return (
    <div className="rel-tasks">
      <span className="field-label">
        Included tasks · {ticked} of {tasks.length}
      </span>
      <ul className="rel-task-list">
        {tasks.map((task) => (
          <li key={task.issueId}>
            <label className="rel-task">
              <input
                type="checkbox"
                checked={!leftOut.includes(task.issueId)}
                disabled={disabled}
                onChange={() => onTick(task.issueId)}
              />
              <StatusIcon status={task.status} />
              <span className="mono muted rel-task-key">{task.key}</span>
              <span className="rel-task-title">{task.title}</span>
              {task.prNumber !== null ? <span className="muted rel-task-pr">#{task.prNumber}</span> : null}
            </label>
          </li>
        ))}
      </ul>
      <p className="dim rel-tasks-hint">Unticked tasks stay out of the release notes. Use this for fixes you don't want to announce.</p>
    </div>
  );
}

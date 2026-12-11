import { Fragment } from "react";
import type { Issue } from "../api";
import { blockedSubTasks } from "../subTasks";

/**
 * The blocked card of a parent whose Blocked comes from its sub-tasks. Nothing
 * on the parent can be answered or resumed, so the card offers no action: it
 * names every blocked sub-task, each a link to the task that needs a person.
 */
export default function WaitingOnSubTasks({ issue, onOpen }: { issue: Pick<Issue, "subTasks">; onOpen: (id: string) => void }) {
  const blocked = blockedSubTasks(issue);
  return (
    <div className="blocked-q qa qa-reason" role="region" aria-label="Why the task is blocked">
      <div className="act-head">
        <span className="chip bad">Blocked</span>
        <strong>Waiting on its sub-tasks</strong>
      </div>
      {blocked.length > 0 ? (
        <p>
          {blocked.map((sub, index) => (
            <Fragment key={sub.id}>
              {separator(index, blocked.length)}
              <button type="button" className="link" title={sub.title} onClick={() => onOpen(sub.id)}>
                {sub.key}
              </button>
            </Fragment>
          ))}
          {blocked.length === 1 ? " is blocked." : " are blocked."}
        </p>
      ) : null}
      <p className="dim blocked-hint">This task's status follows from its sub-tasks. Open one to unblock it.</p>
    </div>
  );
}

/** What goes before the key at `index` in "K1, K2 and K3". */
function separator(index: number, count: number): string {
  if (index === 0) return "";
  return index === count - 1 ? " and " : ", ";
}

import { useEffect, useRef, useState } from "react";
import { loadBoard, type IssueSummary } from "./api";
import { hasSubTasks as anySubTasks, type SubTaskMode } from "./subTasks";

/** What the board and the list draw. In Flat, or with no sub-task known, the flat list itself.
 *  In Parents, the server's top-level answer; null until the first one lands. */
export function useBoardTasks(
  workspaceId: string,
  flat: IssueSummary[],
  showDone: boolean,
  mode: SubTaskMode,
): { issues: IssueSummary[] | null; hasSubTasks: boolean } {
  const hasSubTasks = anySubTasks(flat);
  const parents = mode === "parents" && hasSubTasks;
  const [answer, setAnswer] = useState<{ workspaceId: string; issues: IssueSummary[] } | null>(null);
  const ticket = useRef(0);

  // `flat` is a new array on every refresh of the app, which is what reloads the answer.
  useEffect(() => {
    if (!parents) return;
    const mine = ++ticket.current;
    loadBoard(workspaceId, showDone, true).then(
      (issues) => {
        if (mine === ticket.current) setAnswer({ workspaceId, issues });
      },
      // A failed reload keeps the last answer on screen; the next refresh tries again.
      () => {},
    );
  }, [workspaceId, showDone, flat, parents]);

  if (!parents) return { issues: flat, hasSubTasks };
  return { issues: answer?.workspaceId === workspaceId ? answer.issues : null, hasSubTasks };
}

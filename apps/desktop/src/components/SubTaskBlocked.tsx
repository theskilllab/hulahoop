import type { SubTaskSummary } from "../api";
import { blockedSubTasks } from "../subTasks";
import "./SubTaskBlocked.css";

/** How many keys the chip names before it counts the rest. */
const SHOWN = 2;

/**
 * The red chip on a parent with a blocked sub-task, whatever the parent's own
 * status: it says which sub-tasks wait for an answer, so a blocked parent never
 * shows less than an unblocked one. Every key is in its title.
 */
export default function SubTaskBlocked({ issue }: { issue: { status: string; subTasks?: SubTaskSummary[] } }) {
  const keys = blockedSubTasks(issue).map((sub) => sub.key);
  if (keys.length === 0) return null;
  const rest = keys.length - SHOWN;
  return (
    <span className="chip bad sub-blocked" title={`Blocked sub-tasks: ${keys.join(", ")}`}>
      Blocked: {keys.slice(0, SHOWN).join(", ")}
      {rest > 0 ? ` +${rest}` : null}
    </span>
  );
}

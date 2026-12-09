import type { SubTaskSummary } from "../api";
import "./SubTaskBlocked.css";

/** How many keys the chip names before it counts the rest. */
const SHOWN = 2;

/**
 * The red chip on a parent whose sub-task is blocked while the parent itself is
 * not: its status only turns Blocked when every unfinished sub-task is, so the
 * chip says which ones wait for an answer. Every key is in its title.
 */
export default function SubTaskBlocked({ issue }: { issue: { status: string; subTasks?: SubTaskSummary[] } }) {
  if (issue.status === "blocked") return null;
  const keys = (issue.subTasks ?? []).filter((sub) => sub.status === "blocked").map((sub) => sub.key);
  if (keys.length === 0) return null;
  const rest = keys.length - SHOWN;
  return (
    <span className="chip bad sub-blocked" title={`Blocked sub-tasks: ${keys.join(", ")}`}>
      Blocked: {keys.slice(0, SHOWN).join(", ")}
      {rest > 0 ? ` +${rest}` : null}
    </span>
  );
}

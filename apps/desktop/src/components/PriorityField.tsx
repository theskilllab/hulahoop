import type { Issue } from "../api";
import Select from "./Select";
import { PriorityIcon, priorityChoices, priorityLabel } from "./TaskBits";
import "./PriorityField.css";

/**
 * A task's priority in its panel. A sub-task ranks by its parent's priority,
 * so it shows that one and offers no choice: the setting lives on the parent,
 * one link away.
 */
export default function PriorityField({
  issue,
  onSave,
  onOpen,
}: {
  issue: Pick<Issue, "priority" | "parent">;
  onSave: (priority: string) => void;
  onOpen: (id: string) => void;
}) {
  const parent = issue.parent;
  if (!parent?.priority) {
    return <Select label="Priority" value={issue.priority} options={priorityChoices} onChange={onSave} />;
  }
  return (
    <span className="priority-inherited">
      <PriorityIcon priority={parent.priority} />
      {priorityLabel(parent.priority)}
      <span className="muted">set on</span>
      <button type="button" className="linkbtn mono" onClick={() => onOpen(parent.id)}>
        {parent.key}
      </button>
    </span>
  );
}

import type { Milestone } from "./api";
import type { SelectOption } from "./components/Select";

const option = (milestone: Milestone): SelectOption => ({ value: milestone.id, label: milestone.title });

/** The milestones a task may be given: "None", the open ones that fit its project, and the one it has. */
export function milestoneChoices(
  milestones: Milestone[],
  projectId: string | null,
  currentId: string | null,
): { value: string; options: SelectOption[] } {
  const offered = milestones.filter(
    (milestone) => milestone.status === "open" && (milestone.projectId === null || milestone.projectId === projectId),
  );
  const options: SelectOption[] = [{ value: "", label: "None" }, ...offered.map(option)];
  const current = milestones.find((milestone) => milestone.id === currentId);
  if (!current) return { value: "", options };
  // The task's own milestone is always shown, so its trigger never reads empty
  // even when that milestone is done or belongs to another project.
  if (!offered.includes(current)) {
    options.push(current.status === "open" ? option(current) : { ...option(current), detail: "Completed" });
  }
  return { value: current.id, options };
}

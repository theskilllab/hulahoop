import { useState } from "react";
import type { Project } from "../api";
import Icon from "../Icon";
import type { SubTaskMode } from "../subTasks";
import type { StatusPill } from "../taskStatusFilter";
import ActiveAllSeg from "./ActiveAllSeg";
import FilterPill, { FilterPillRow } from "./FilterPill";
import { MultiSelect, type SelectOption } from "./Select";
import Seg, { type SegOption } from "./Seg";
import Sheet from "./Sheet";
import "./TaskTools.css";

/** How the Tasks screen draws its tasks. */
export type TaskLayout = "board" | "list";

/** Board | List, the same on the Mac's header and the phone's toolbar. */
export const LAYOUT_OPTIONS: SegOption<TaskLayout>[] = [
  { value: "board", label: "Board" },
  { value: "list", label: "List" },
];

/** Parents | Flat, the same on the Mac's header and in the phone's Filters sheet. */
export const SUB_TASK_OPTIONS: SegOption<SubTaskMode>[] = [
  { value: "parents", label: "Parents", title: "Show parent tasks only. Sub-tasks sit behind the marker" },
  { value: "flat", label: "Flat", title: "Show every task, sub-tasks included" },
];

/** The project picker's choices: tasks without a project, then each project. */
export function projectOptions(projects: Project[]): SelectOption[] {
  return [
    { value: "none", label: "No project" },
    ...projects.map((entry) => ({ value: entry.id, label: entry.prefix ? `${entry.prefix} · ${entry.name}` : entry.name })),
  ];
}

interface PickerProps {
  projects: Project[];
  values: string[];
  onChange: (values: string[]) => void;
  /** Drawn as the phone's filter pill. */
  pill?: boolean;
}

/** The project picker, the same on the Mac's header and the phone's toolbar. */
export function ProjectPicker({ projects, values, onChange, pill }: PickerProps) {
  return (
    <MultiSelect
      label="Project"
      allLabel="All projects"
      noun="projects"
      values={values}
      onChange={onChange}
      options={projectOptions(projects)}
      pill={pill}
    />
  );
}

interface Props {
  layout: TaskLayout;
  onLayout: (layout: TaskLayout) => void;
  mode: SubTaskMode;
  onMode: (mode: SubTaskMode) => void;
  /** Whether any task has sub-tasks; Parents | Flat means nothing without one. */
  anySubTasks: boolean;
  showDone: boolean;
  onShowDone: (show: boolean) => void;
  doneCount: number;
  projects: Project[];
  projectFilter: string[];
  onProjectFilter: (filter: string[]) => void;
  /** The list's status pills; empty on the board. */
  statusPills: StatusPill[];
  status: string | null;
  onStatus: (status: string | null) => void;
  onNew: () => void;
}

/**
 * The phone's Tasks toolbar: Board | List, Filters and New task, the project
 * picker under them, and the Filters sheet holding what the Mac's header shows
 * inline. The state stays with the Tasks screen.
 */
export default function TaskTools(props: Props) {
  const [filtersOpen, setFiltersOpen] = useState(false);
  const { layout, onLayout, mode, anySubTasks, showDone, onNew } = props;
  const on = (anySubTasks && mode === "flat" ? 1 : 0) + (showDone ? 1 : 0);
  return (
    <div className="task-tools">
      <div className="tt-row">
        <Seg<TaskLayout> label="Layout" value={layout} onChange={onLayout} options={LAYOUT_OPTIONS} />
        <FilterPill opensDialog pressed={on > 0} count={on > 0 ? on : undefined} icon={<Icon name="filter" size={14} />} onClick={() => setFiltersOpen(true)}>
          Filters
        </FilterPill>
        <FilterPill pressed={false} className="tt-new" icon={<Icon name="plus" size={14} />} onClick={onNew}>
          New task
        </FilterPill>
      </div>
      <FilterPillRow label="Show">
        <ProjectPicker pill projects={props.projects} values={props.projectFilter} onChange={props.onProjectFilter} />
        {props.statusPills.map((pill) => (
          <FilterPill key={pill.status ?? ""} pressed={props.status === pill.status} count={pill.count} onClick={() => props.onStatus(pill.status)}>
            {pill.label}
          </FilterPill>
        ))}
      </FilterPillRow>
      {filtersOpen ? <FiltersSheet {...props} onClose={() => setFiltersOpen(false)} /> : null}
    </div>
  );
}

/** Parents | Flat and Active | All; each acts at once, and Done closes. */
function FiltersSheet({ mode, onMode, anySubTasks, showDone, onShowDone, doneCount, onClose }: Props & { onClose: () => void }) {
  return (
    <Sheet title="Filters" onClose={onClose}>
      {anySubTasks ? (
        <div className="tt-filter">
          <Seg<SubTaskMode> label="Sub-tasks" value={mode} onChange={onMode} options={SUB_TASK_OPTIONS} />
          <p className="dim small">Parents shows a marker for sub-tasks. Flat lists every task.</p>
        </div>
      ) : null}
      <div className="tt-filter">
        <ActiveAllSeg
          label="Which tasks"
          all={showDone}
          hidden={showDone ? 0 : doneCount}
          onChange={onShowDone}
          activeTitle="Hide done tasks"
          allTitle={doneCount ? `Also load ${doneCount} done tasks` : "Show done tasks too"}
        />
      </div>
    </Sheet>
  );
}

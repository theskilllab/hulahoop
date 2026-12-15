import { useCallback, useEffect, useMemo, useState, type MouseEvent } from "react";
import {
  fmtGb,
  moveIssue,
  updateIssue,
  type Agent,
  type Artifact,
  type IssueStatus,
  type IssueSummary,
  type Milestone,
  type Project,
  type Run,
  type RunnerCapacity,
} from "../api";
import ContextMenu, { type MenuItem } from "../components/ContextMenu";
import Seg from "../components/Seg";
import SidePanel from "../components/SidePanel";
import SubTaskSheet from "../components/SubTaskSheet";
import TaskBoard, { FALLBACK_COLUMNS, isDoneStatus, type Column } from "../components/TaskBoard";
import TaskList from "../components/TaskList";
import TaskLoadState from "../components/TaskLoadState";
import TaskTools, { LAYOUT_OPTIONS, ProjectPicker, SUB_TASK_OPTIONS, type TaskLayout } from "../components/TaskTools";
import { Transcript } from "../components/prose";
import { useToast } from "../components/Toast";
import Icon from "../Icon";
import PageHeader from "../PageHeader";
import { useBackControl } from "../backControl";
import { useRunnerCapacity } from "../runnerCapacity";
import { parentMoveLabel, parentMoved } from "../subTaskPanel";
import { SUBS_KEY, focusSubTaskAdd, hasSubTasks, readMode, topLevelOf, type SubTaskMode } from "../subTasks";
import { READY, type TaskLoad } from "../taskLoad";
import { applyStatusFilter, statusPills } from "../taskStatusFilter";
import { useDevice } from "../useDevice";
import IssueDetail, { useIssueDetail, type DraftUpdate, type TaskDraft } from "./IssueDetail";
import { subTaskEntry, subTaskMenuItems } from "./taskMenus";

const LAYOUT_KEY = "hulahoop.tasks.layout";
const PANEL_KEY = "hulahoop.tasks.panel";
/** `1 of 8 running · 2 queued · needs 3.1 GB more memory`: the host at a
 *  glance. The running count is out of the runner's cap when it has one.
 *  Queued runs are named only while there are some, with how much more memory
 *  (or disk space) the first of them needs before it can start, when room is
 *  what it waits for, in the words of that run's own sentence.
 *  `· 1 paused for memory` is added when the host is short and a run gave way. */
export function capacityLine(capacity: RunnerCapacity): string {
  const parts = [
    capacity.maxRuns ? `${capacity.running} of ${capacity.maxRuns} running` : `${capacity.running} running`,
  ];
  if (capacity.waiting > 0) {
    parts.push(`${capacity.waiting} queued`);
    if (capacity.shortBytes) {
      parts.push(`needs ${fmtGb(capacity.shortBytes)} more ${capacity.shortOf === "disk" ? "disk space" : "memory"}`);
    }
  }
  if (capacity.paused > 0) parts.push(`${capacity.paused} paused for memory`);
  return parts.join(" · ");
}

/** `N open · capacity`; the count is left out while the list has not landed. */
function headerLine(openCount: number | null, capacity: RunnerCapacity | null): string | undefined {
  const parts = [openCount === null ? null : `${openCount} open`, capacity ? capacityLine(capacity) : null];
  return parts.filter(Boolean).join(" · ") || undefined;
}

/** The header filter holds project ids and "none" (tasks without a project); [] means all. */
function matchesProjectFilter(projectId: string | null, filter: string[]): boolean {
  return filter.length === 0 || filter.includes(projectId ?? "none");
}

type Props = {
  workspaceId: string;
  issues: IssueSummary[];
  projects: Project[];
  agents: Agent[];
  milestones: Milestone[];
  columns?: Column[];
  projectFilter: string[];
  onProjectFilter: (filter: string[]) => void;
  /** Whether done tasks are loaded (All) or left on the server (Active). */
  showDone: boolean;
  onShowDone: (show: boolean) => void;
  /** Done tasks in the current project filter, loaded or not. */
  doneCount: number;
  /** The task open in the side panel, if any. */
  openId: string | null;
  onOpen: (id: string | null) => void;
  onNew: () => void;
  artifacts: Artifact[];
  onOpenArtifact: (id: string) => void;
  /** Shows this agent's live run on the Agents screen. */
  onOpenAgent: (agentId: string) => void;
  /** Shows the milestones page, where a release a task asked for opens. */
  onOpenRelease?: () => void;
  onChanged: () => void | Promise<void>;
  /** The open task's key and title once its detail has loaded, for Lumi's context. */
  onDetail?: (detail: { id: string; key: string; title: string } | null) => void;
  /** Whether `issues` is this workspace's landed list; until it is, the board area says why it is empty. */
  load?: TaskLoad;
  /** Loads the list again after a failed first load. */
  onRetry?: () => Promise<void> | void;
};

/** Tasks as a board or a list, with the open task in a panel from the right. */
export default function Tasks({
  workspaceId,
  issues,
  projects,
  agents,
  milestones,
  columns: declared,
  projectFilter,
  onProjectFilter,
  showDone,
  onShowDone,
  doneCount,
  openId,
  onOpen,
  onNew,
  artifacts,
  onOpenArtifact,
  onOpenAgent,
  onOpenRelease,
  onChanged,
  onDetail,
  load = READY,
  onRetry,
}: Props) {
  const phone = useDevice() === "phone";
  const [layout, setLayout] = useState<TaskLayout>(() => (localStorage.getItem(LAYOUT_KEY) === "list" ? "list" : "board"));
  const [docked, setDocked] = useState(() => localStorage.getItem(PANEL_KEY) === "docked");
  const [menu, setMenu] = useState<{ x: number; y: number; issue: IssueSummary } | null>(null);
  const [subMenu, setSubMenu] = useState<{ x: number; y: number; issue: IssueSummary; anchor: HTMLElement } | null>(null);
  const [mode, setMode] = useState<SubTaskMode>(readMode);
  const [statusChoice, setStatusChoice] = useState<string | null>(null);
  // The task whose panel should focus its field for adding sub-tasks once it has loaded.
  const [addSubTasksTo, setAddSubTasksTo] = useState<string | null>(null);
  const [transcript, setTranscript] = useState<Run | null>(null);
  const [toast, showToast] = useToast();
  const detail = useIssueDetail(openId);
  const capacity = useRunnerCapacity();
  // Unsent comments and description edits, per task. The panel remounts for
  // each task, so drafts kept inside it were gone after a click on another card.
  const [drafts, setDrafts] = useState<Record<string, TaskDraft>>({});
  const updateDraft = useCallback((id: string, key: keyof TaskDraft, update: (current: string | undefined) => string | undefined) => {
    setDrafts((all) => {
      const current = all[id]?.[key];
      const next = update(current);
      if (next === current) return all;
      const entry: TaskDraft = { ...all[id], [key]: next };
      if (next === undefined || (key === "comment" && next === "")) delete entry[key];
      const copy = { ...all };
      if (Object.keys(entry).length) copy[id] = entry;
      else delete copy[id];
      return copy;
    });
  }, []);
  const forgetDraft = useCallback((id: string) => {
    setDrafts((all) => {
      if (!(id in all)) return all;
      const copy = { ...all };
      delete copy[id];
      return copy;
    });
  }, []);
  // A deleted task's id never comes back, so its drafts could never be sent.
  useEffect(() => {
    if (detail.goneId) forgetDraft(detail.goneId);
  }, [detail.goneId, forgetDraft]);

  useEffect(() => localStorage.setItem(LAYOUT_KEY, layout), [layout]);
  useEffect(() => localStorage.setItem(SUBS_KEY, mode), [mode]);
  useEffect(() => localStorage.setItem(PANEL_KEY, docked ? "docked" : "floating"), [docked]);
  useEffect(() => setTranscript(null), [openId]);
  // Registered after the panel's own Back, so a swipe leaves the transcript first.
  useBackControl(() => setTranscript(null), Boolean(transcript));

  const columns = declared?.length ? declared : FALLBACK_COLUMNS;
  const title = (status: string) => columns.find((column) => column.status === status)?.title ?? status.replace(/_/g, " ");
  const inFilter = useMemo(
    () => issues.filter((issue) => matchesProjectFilter(issue.projectId, projectFilter)),
    [issues, projectFilter],
  );
  const anySubTasks = hasSubTasks(issues);
  const parents = mode === "parents" && anySubTasks;
  // Filtered first, so a sub-task whose parent the filter leaves out is its own card.
  const shown = useMemo(() => (parents ? topLevelOf(inFilter) : inFilter), [parents, inFilter]);
  // The phone's list narrows by status; a choice no longer offered falls back to Active.
  const pills = phone && layout === "list" ? statusPills(shown, columns) : [];
  const status = pills.some((pill) => pill.status === statusChoice) ? statusChoice : null;
  const listed = useMemo(() => applyStatusFilter(shown, status), [shown, status]);
  const hiddenDone = showDone ? 0 : doneCount;
  // Counts the flat list, so the number does not change with Parents | Flat.
  const openCount = inFilter.filter((issue) => !isDoneStatus(issue.status)).length;

  async function refreshAll() {
    await Promise.all([onChanged(), detail.reload()]);
  }

  async function move(issue: IssueSummary, status: IssueStatus) {
    try {
      const moved = await moveIssue(issue.id, status);
      showToast(issue.subTasks.length ? parentMoved(issue.key, status, moved.status, title) : `${issue.key} → ${title(status)}`);
      await refreshAll();
    } catch (cause) {
      showToast(cause instanceof Error ? cause.message : String(cause), true);
      // A refused move leaves the task where the server holds it, so the board redraws from there.
      await refreshAll();
    }
  }

  async function assign(issue: IssueSummary, mine: boolean) {
    try {
      await updateIssue(issue.id, mine ? { assigneeType: "human", assigneeId: "me" } : { assigneeType: null, assigneeId: null });
      showToast(mine ? `${issue.key} assigned to you` : `${issue.key} unassigned`);
      await refreshAll();
    } catch (cause) {
      showToast(cause instanceof Error ? cause.message : String(cause), true);
    }
  }

  function openMenu(issue: IssueSummary, event: MouseEvent<HTMLElement>) {
    event.preventDefault();
    setMenu({ x: event.clientX, y: event.clientY, issue });
  }

  function openSubMenu(issue: IssueSummary, anchor: HTMLElement) {
    const box = anchor.getBoundingClientRect();
    setSubMenu({ x: box.left, y: box.bottom + 2, issue, anchor });
  }

  function addSubTasks(id: string) {
    setAddSubTasksTo(id);
    onOpen(id);
  }

  function menuItems(issue: IssueSummary): MenuItem[] {
    // A parent's moves move its sub-tasks, so one may name the status it already shows.
    const parent = issue.subTasks.length > 0;
    const moves = (issue.moves ?? []).filter((status) => parent || status !== issue.status);
    const moveLabel = (status: IssueStatus) => (parent ? parentMoveLabel(status) : null) ?? `Move to ${title(status)}`;
    return [
      { label: "Open", hint: "↵", onSelect: () => onOpen(issue.id) },
      {
        label: "Copy ID",
        onSelect: () => {
          void navigator.clipboard?.writeText(issue.key).then(
            () => showToast(`Copied ${issue.key}`),
            () => showToast("Could not copy", true),
          );
        },
      },
      subTaskEntry(issue, onOpen, addSubTasks),
      ...(moves.length ? (["separator"] as MenuItem[]) : []),
      ...moves.map((status) => ({ label: moveLabel(status), onSelect: () => void move(issue, status) })),
      "separator",
      issue.assignee?.type === "human"
        ? { label: "Unassign", onSelect: () => void assign(issue, false) }
        : { label: "Assign to me", onSelect: () => void assign(issue, true) },
    ];
  }

  const opener = () => (openId ? document.querySelector<HTMLElement>(`[data-issue-id="${openId}"]`) : null);
  const issue = detail.issue && detail.issue.id === openId ? detail.issue : null;
  const summary = shown.find((entry) => entry.id === openId) ?? issues.find((entry) => entry.id === openId) ?? null;
  const agentName = (id: string) => agents.find((agent) => agent.id === id)?.name ?? "Agent";
  const onDraft: DraftUpdate = (key, update) => {
    if (issue) updateDraft(issue.id, key, update);
  };

  useEffect(() => {
    if (!addSubTasksTo || issue?.id !== addSubTasksTo) return;
    focusSubTaskAdd();
    setAddSubTasksTo(null);
  }, [addSubTasksTo, issue]);

  // The fields, not the task: a reload hands over a new object for the same task.
  const [detailId, detailKey, detailTitle] = [issue?.id, issue?.key, issue?.title];
  useEffect(() => {
    onDetail?.(detailId && detailKey && detailTitle !== undefined ? { id: detailId, key: detailKey, title: detailTitle } : null);
  }, [onDetail, detailId, detailKey, detailTitle]);

  return (
    <section className="screen fill tasks-screen">
      <PageHeader
        title="Tasks"
        subtitle={headerLine(load.state === "ready" ? openCount : null, capacity)}
        subtitleHint={capacity && capacity.waiting > 0 ? (capacity.shortReason ?? undefined) : undefined}
        actions={
          phone ? undefined : (
            <>
              <ProjectPicker projects={projects} values={projectFilter} onChange={onProjectFilter} />
              <Seg<TaskLayout> label="Layout" value={layout} onChange={setLayout} options={LAYOUT_OPTIONS} />
              {anySubTasks ? <Seg<SubTaskMode> label="Sub-tasks" value={mode} onChange={setMode} options={SUB_TASK_OPTIONS} /> : null}
              <Seg<"active" | "all">
                label="Which tasks"
                value={showDone ? "all" : "active"}
                onChange={(value) => onShowDone(value === "all")}
                options={[
                  { value: "active", label: "Active", title: "Hide done tasks" },
                  {
                    value: "all",
                    label: (
                      <>
                        All{!showDone && doneCount ? <span className="dim"> +{doneCount}</span> : null}
                      </>
                    ),
                    title: doneCount ? `Also load ${doneCount} done tasks` : "Show done tasks too",
                  },
                ]}
              />
              <button type="button" className="primary" onClick={onNew} title="New task (⌘N)">
                <Icon name="plus" size={14} /> New task <kbd>⌘N</kbd>
              </button>
            </>
          )
        }
      />
      {phone ? (
        <TaskTools
          {...{ layout, mode, anySubTasks, showDone, onShowDone, doneCount, projects, projectFilter, onProjectFilter, onNew }}
          onLayout={setLayout}
          onMode={setMode}
          statusPills={pills}
          status={status}
          onStatus={setStatusChoice}
        />
      ) : null}

      <div className="tasks-work">
        {load.state !== "ready" ? (
          <TaskLoadState load={load} onRetry={onRetry} />
        ) : layout === "board" ? (
          <TaskBoard
            issues={shown}
            columns={columns}
            selectedId={openId}
            hiddenDone={hiddenDone}
            onOpen={(id) => onOpen(id)}
            onMenu={openMenu}
            onMove={(entry, status) => void move(entry, status)}
            onShowDone={() => onShowDone(true)}
            onSubTasks={openSubMenu}
          />
        ) : (
          <TaskList
            issues={listed}
            columns={columns}
            milestones={milestones}
            selectedId={openId}
            onOpen={(id) => onOpen(id)}
            onMenu={openMenu}
            onSubTasks={openSubMenu}
          />
        )}

        {openId ? (
          <SidePanel
            key={openId}
            label={summary ? `Task ${summary.key}` : "Task"}
            title={
              transcript ? (
                <button type="button" className="linkbtn tx-back" autoFocus onClick={() => setTranscript(null)}>
                  ← Back to {issue?.key ?? summary?.key ?? "Task"}
                </button>
              ) : (
                <span className="mono">{issue?.key ?? summary?.key ?? "Task"}</span>
              )
            }
            onClose={() => onOpen(null)}
            onEscape={() => {
              if (!transcript) return false;
              setTranscript(null);
              return true;
            }}
            returnFocus={opener}
            docked={docked}
            onDockChange={setDocked}
          >
            {issue ? (
              <>
                {transcript ? (
                  <Transcript
                    runId={transcript.id}
                    runStatus={issue.runs.find((run) => run.id === transcript.id)?.status ?? transcript.status}
                    agentName={agentName(transcript.agentId)}
                    issueKey={issue.key}
                    credentialSource={
                      issue.runs.find((run) => run.id === transcript.id)?.credentialSource ?? transcript.credentialSource ?? null
                    }
                  />
                ) : null}
                {/* Stays mounted under the transcript, so drafts survive a look at a run. */}
                <div hidden={Boolean(transcript)}>
                  <IssueDetail
                    issue={issue}
                    draft={drafts[issue.id] ?? {}}
                    onDraft={onDraft}
                    workspaceId={workspaceId}
                    agents={agents}
                    projects={projects}
                    milestones={milestones}
                    columns={columns}
                    artifacts={artifacts.filter((artifact) => artifact.issueId === issue.id)}
                    onOpenArtifact={onOpenArtifact}
                    onChanged={refreshAll}
                    onOpenTranscript={setTranscript}
                    onOpenLiveView={onOpenAgent}
                    onSaved={(message, undo) => showToast(message, false, undo)}
                    onError={(message) => showToast(message, true)}
                    issues={issues}
                    onOpen={(id) => onOpen(id)}
                    onOpenRelease={onOpenRelease}
                  />
                </div>
              </>
            ) : detail.error ? (
              <p className="error">{detail.error}</p>
            ) : (
              <p className="dim small side-panel-loading">Loading task…</p>
            )}
          </SidePanel>
        ) : null}
      </div>

      {menu ? (
        <ContextMenu
          x={menu.x}
          y={menu.y}
          label={`Actions for ${menu.issue.key}`}
          items={menuItems(menu.issue)}
          onClose={() => setMenu(null)}
          returnFocus={() => document.querySelector<HTMLElement>(`[data-issue-id="${menu.issue.id}"]`)}
        />
      ) : null}
      {subMenu && phone ? (
        <SubTaskSheet parent={subMenu.issue} statusTitle={title} onOpen={onOpen} onClose={() => setSubMenu(null)} />
      ) : subMenu ? (
        <ContextMenu
          wide
          x={subMenu.x}
          y={subMenu.y}
          label={`Sub-tasks of ${subMenu.issue.key}`}
          items={subTaskMenuItems(subMenu.issue, title, onOpen)}
          onClose={() => setSubMenu(null)}
          returnFocus={() => subMenu.anchor}
        />
      ) : null}
      {toast}
    </section>
  );
}

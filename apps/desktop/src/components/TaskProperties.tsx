import { useEffect, useRef, useState } from "react";
import { gql, moveIssue, type updateIssue, type Agent, type Issue, type Milestone, type Project } from "../api";
import PriorityField from "./PriorityField";
import ReleasedIn from "./ReleasedIn";
import Select, { type SelectOption } from "./Select";
import TaskPullRequest from "./TaskPullRequest";
import { type Column } from "./TaskBoard";
import { RunStatusChip, shownStatus, TurnLine, assigneeChoices, assigneeKey, isLiveRun, parseAssigneeKey } from "./TaskBits";
import { type RunAction } from "./TaskActions";
import { milestoneChoices } from "../milestoneChoices";
import { parentMoved } from "../subTaskPanel";
import { requestRelease } from "../releaseOpen";
import { useIssueRelease } from "../useReleases";

/** The task's properties: status, priority, assignee, due date, project, milestone, pull request, release, run and turn. */
export default function Properties({
  issue,
  agents,
  projects,
  milestones,
  columns,
  busy,
  run,
  save,
  onOpen,
  onOpenRelease,
}: {
  issue: Issue;
  agents: Agent[];
  projects: Project[];
  milestones: Milestone[];
  columns: Column[];
  busy: string | null;
  run: RunAction;
  save: (patch: Parameters<typeof updateIssue>[1], saved?: string) => Promise<boolean>;
  onOpen: (id: string) => void;
  onOpenRelease?: () => void;
}) {
  const release = useIssueRelease(issue);
  const title = (status: string) => columns.find((column) => column.status === status)?.title ?? status.replace(/_/g, " ");
  // A parent's move moves its sub-tasks, and the toast says where that left the parent.
  const move = (status: string) => {
    let saved = `Moved to ${title(status)}`;
    void run(
      "move",
      async () => {
        const moved = await moveIssue(issue.id, status);
        if (issue.subTasks?.length) saved = parentMoved(issue.key, status, moved.status, title);
      },
      () => saved,
    );
  };
  const moves = (issue.moves ?? []).filter((status) => status !== issue.status);
  const milestoneSelect = milestoneChoices(milestones, issue.projectId, issue.milestoneId);
  // The server only moves a task between projects while no run is live: a run
  // is working in the old checkout.
  const live = Boolean(issue.currentRun && isLiveRun(issue.currentRun.status));
  const projectChoices: SelectOption[] = [
    ...(issue.projectId && !projects.some((project) => project.id === issue.projectId)
      ? [{ value: issue.projectId, label: issue.projectName ?? "Project" }]
      : []),
    ...projects.map((project) => ({ value: project.id, label: project.name })),
    { value: "", label: "No project" },
  ];

  return (
    <dl className="props">
      <dt>Status</dt>
      <dd>
        <Select
          label="Status"
          value={issue.status}
          options={[issue.status, ...moves].map((status) => ({ value: status, label: title(status) }))}
          disabled={busy !== null || moves.length === 0}
          title={moves.length ? undefined : issue.subTasks?.length ? "Its status follows from its sub-tasks" : "The workflow declares no moves from here"}
          onChange={move}
        />
      </dd>

      <dt>Priority</dt>
      <dd>
        <PriorityField issue={issue} onSave={(priority) => void save({ priority })} onOpen={onOpen} />
      </dd>

      <dt>Assignee</dt>
      <dd>
        <Select
          label="Assignee"
          value={assigneeKey(issue.assignee)}
          options={assigneeChoices(agents)}
          onChange={(key) => void save(parseAssigneeKey(key))}
        />
      </dd>

      <dt>Due</dt>
      <dd className="props-due">
        <DueInput value={issue.dueDate} onSave={(dueDate) => void save({ dueDate })} />
        {issue.dueDate ? (
          <button type="button" className="icon-btn" aria-label="Clear due date" title="Clear due date" onClick={() => void save({ dueDate: null })}>
            ×
          </button>
        ) : null}
      </dd>

      <dt>Project</dt>
      <dd className="props-project">
        <Select
          label="Project"
          value={issue.projectId ?? ""}
          options={projectChoices}
          disabled={busy !== null || live}
          title={live ? "Wait for the run to finish before moving the task" : undefined}
          onChange={(projectId) => void save({ projectId: projectId || null })}
        />
        {issue.projectId ? null : <span className="dim small">No project · runs without a checkout</span>}
      </dd>

      <dt>Milestone</dt>
      <dd>
        <Select
          label="Milestone"
          value={milestoneSelect.value}
          options={milestoneSelect.options}
          onChange={(id) => {
            const milestoneId = id || null;
            void run(
              "milestone",
              () =>
                gql(`mutation ($id: UUID!, $milestoneId: UUID) { setIssueMilestone(issueId: $id, milestoneId: $milestoneId) { id } }`, {
                  id: issue.id,
                  milestoneId,
                }),
              "Saved",
            );
          }}
        />
      </dd>

      <dt>Pull request</dt>
      <dd className="props-text">
        {issue.prUrl ? (
          <PullRequestChip url={issue.prUrl} number={issue.prNumber} />
        ) : (
          <span className="dim">None linked</span>
        )}
        <TaskPullRequest pullRequest={issue.pullRequest} onDone={(said) => void run("pull request", async () => undefined, said)} />
      </dd>
      <ReleasedIn release={release} onOpen={(target) => { requestRelease(target); onOpenRelease?.(); }} />

      {issue.currentRun ? (
        <>
          <dt>Run</dt>
          <dd className="props-text">
            <RunStatusChip status={shownStatus(issue.currentRun)} />
          </dd>
        </>
      ) : null}

      {issue.turnNumber != null ? (
        <>
          <dt>Turn</dt>
          <dd className="props-text">
            <TurnLine issue={issue} />
          </dd>
        </>
      ) : null}
    </dl>
  );
}

/** A pull request's chip: its number, linking to it. */
function PullRequestChip({ url, number }: { url: string; number: number | null }) {
  return (
    <a className="chip info" href={url} target="_blank" rel="noreferrer">
      #{number ?? "PR"}
    </a>
  );
}

/**
 * A date field that saves once the date is whole: on blur, on Enter, or when
 * the picker hands over a complete date. Typing a year digit by digit does not
 * save four times, and a poll does not reset the field while it has focus.
 */
function DueInput({ value, onSave }: { value: string | null; onSave: (value: string | null) => void }) {
  const [draft, setDraft] = useState(value ?? "");
  const focused = useRef(false);
  useEffect(() => {
    if (!focused.current) setDraft(value ?? "");
  }, [value]);
  const commit = (next: string) => {
    if ((next || null) === (value || null)) return;
    if (next && !/^(19|20|21)\d\d-\d\d-\d\d$/.test(next)) return;
    onSave(next || null);
  };
  return (
    <input
      type="date"
      aria-label="Due date"
      className={draft ? undefined : "date-empty"}
      value={draft}
      onFocus={() => (focused.current = true)}
      onBlur={() => {
        focused.current = false;
        commit(draft);
      }}
      onChange={(event) => {
        setDraft(event.target.value);
        if (!focused.current) commit(event.target.value);
      }}
      onKeyDown={(event) => {
        if (event.key === "Enter") commit(draft);
      }}
    />
  );
}

import { useState } from "react";
import {
  gql,
  updateIssue,
  type Agent,
  type Artifact,
  type Issue,
  type IssueSummary,
  type Milestone,
  type Project,
  type Run,
} from "../api";
import Activity from "../components/Activity";
import AgentBox from "../components/AgentBox";
import ArtifactsSection from "../components/ArtifactsSection";
import PartOf from "../components/PartOf";
import ProposedFrom from "../components/ProposedFrom";
import ReadyMarker from "../components/ReadyMarker";
import SubTasksSection from "../components/SubTasksSection";
import Actions, { type Saved } from "../components/TaskActions";
import Properties from "../components/TaskProperties";
import { DescriptionField, TitleField } from "../components/TaskText";
import { useFileDragOver } from "../components/useFileDragOver";
import { type Column } from "../components/TaskBoard";

export { useIssueDetail } from "../useIssueDetail";

/** What a person has typed on a task and not sent yet. The task screen keeps
 *  these per task, so opening another task and coming back loses nothing. */
export type TaskDraft = {
  comment?: string;
  /** Set while the description is being edited; `undefined` means not editing. */
  description?: string;
};

export type DraftUpdate = (key: keyof TaskDraft, update: (current: string | undefined) => string | undefined) => void;

type Props = {
  issue: Issue;
  draft: TaskDraft;
  onDraft: DraftUpdate;
  workspaceId: string;
  agents: Agent[];
  projects: Project[];
  milestones: Milestone[];
  columns: Column[];
  /** The artifacts that belong to this task. */
  artifacts: Artifact[];
  onOpenArtifact: (id: string) => void;
  onChanged: () => void | Promise<void>;
  onOpenTranscript: (run: Run) => void;
  /** Opens the agent's live view on the Agents screen. */
  onOpenLiveView?: (agentId: string) => void;
  /** A toast; `undo`, when given, puts the change back. */
  onSaved: (message: string, undo?: () => void) => void;
  onError: (message: string) => void;
  /** The app's flat task list: the sub-tasks a parent can link. */
  issues: IssueSummary[];
  /** Opens another task in the panel: a sub-task, or a sub-task's parent. */
  onOpen: (id: string) => void;
  onOpenRelease?: () => void;
};

/** The task itself: what it asks, its files, its activity and its properties. */
export default function IssueDetail({
  issue,
  draft,
  onDraft,
  workspaceId,
  agents,
  projects,
  milestones,
  columns,
  artifacts,
  onOpenArtifact,
  onChanged,
  onOpenTranscript,
  onOpenLiveView,
  onSaved,
  onError,
  issues,
  onOpen,
  onOpenRelease,
}: Props) {
  const [busy, setBusy] = useState<string | null>(null);
  const drag = useFileDragOver();

  /** Runs an action, refreshes, and says whether the action went through. */
  async function run(label: string, action: () => Promise<unknown>, saved?: Saved): Promise<boolean> {
    setBusy(label);
    try {
      await action();
    } catch (cause) {
      onError(cause instanceof Error ? cause.message : String(cause));
      setBusy(null);
      return false;
    }
    try {
      await onChanged();
      if (saved) onSaved(typeof saved === "function" ? saved() : saved);
    } catch (cause) {
      onError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(null);
    }
    return true;
  }

  const save = (patch: Parameters<typeof updateIssue>[1], saved = "Saved") =>
    run("save", () => updateIssue(issue.id, patch), saved);

  return (
    <div className="tpage" {...drag.handlers}>
      <div className="tpage-main">
        {issue.parent ? <PartOf parent={issue.parent} onOpen={onOpen} /> : null}
        {issue.proposedFrom ? <ProposedFrom origin={issue.proposedFrom} onOpen={onOpen} /> : null}
        <TitleField title={issue.title} onSave={(title) => save({ title })} />
        <DescriptionField
          body={issue.body}
          draft={draft.description}
          onDraft={(update) => onDraft("description", update)}
          onSave={(body) => save({ body })}
          marker={<ReadyMarker issue={issue} onChanged={onChanged} onError={onError} />}
        />
        <ArtifactsSection
          artifacts={artifacts}
          workspaceId={workspaceId}
          projectId={issue.projectId}
          issueId={issue.id}
          dragging={drag.dragging}
          onOpen={onOpenArtifact}
          onChanged={onChanged}
          onError={onError}
        />
        {issue.parent ? null : (
          <SubTasksSection
            issue={issue}
            issues={issues}
            columns={columns}
            projects={projects}
            onOpen={onOpen}
            onChanged={onChanged}
            onSaved={onSaved}
            onError={onError}
          />
        )}
        <Activity
          issue={issue}
          agents={agents}
          draft={draft.comment ?? ""}
          onDraft={(update) => onDraft("comment", (current) => update(current ?? ""))}
          onOpenTranscript={onOpenTranscript}
          onOpenTask={onOpen}
          onChanged={onChanged}
          onError={onError}
        />
      </div>
      <aside className="tpage-side" aria-label="Task properties">
        <Properties
          issue={issue}
          agents={agents}
          projects={projects}
          milestones={milestones}
          columns={columns}
          busy={busy}
          run={run}
          save={save}
          onOpen={onOpen}
          onOpenRelease={onOpenRelease}
        />
        <AgentBox
          issue={issue}
          agents={agents}
          busy={busy !== null}
          onStart={() =>
            void run("start", () => gql(`mutation ($id: UUID!) { startRun(issueId: $id) { id status } }`, { id: issue.id }), "Agent started")
          }
          onOpenLiveView={onOpenLiveView}
        />
        <Actions issue={issue} busy={busy} run={run} />
      </aside>
    </div>
  );
}

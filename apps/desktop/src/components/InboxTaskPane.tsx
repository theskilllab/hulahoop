import { useState } from "react";
import { moveIssue, type IssueSummary, type Project, type Repo } from "../api";
import type { InboxItem } from "../inbox";
import { BlockedQuestion } from "./Activity";
import ToolFolders from "./ToolFolders";
import "./InboxTaskPane.css";

/** The repository with a folder this task asked for that still waits for a person. */
function askingRepo(projects: Project[], issue: IssueSummary): Repo | undefined {
  return projects
    .flatMap((project) => project.repos)
    .find((repo) => (repo.toolFolders ?? []).some((folder) => folder.state === "pending" && folder.issueKey === issue.key));
}

/**
 * An Inbox item read as its task: a question to answer, a stopped task to
 * resume or move on, or a task in review that has no pull request yet. A
 * task waiting for a tool folder it asked for has the folder decided here.
 */
export default function InboxTaskPane({
  item,
  projects,
  titleOf,
  onOpenTask,
  onChanged,
  onError,
}: {
  item: InboxItem;
  /** Where the tool folders the task asked for are found. */
  projects: Project[];
  /** The workflow's title for a status. */
  titleOf: (status: string) => string;
  onOpenTask: (id: string) => void;
  onChanged: () => void | Promise<void>;
  onError: (message: string) => void;
}) {
  const { issue, kind } = item;
  const asking = kind === "review" ? undefined : askingRepo(projects, issue);
  return (
    <div className="inbox-task">
      <div className="inbox-task-head">
        <span className="chip mono">{issue.key}</span>
        <button type="button" className="link" onClick={() => onOpenTask(issue.id)}>
          Open task {issue.key} →
        </button>
      </div>
      <h2>{issue.title}</h2>
      {kind === "review" ? (
        <p className="muted">No pull request for this task yet.</p>
      ) : (
        <BlockedQuestion issue={issue} question={issue.pinnedComment ?? null} onChanged={onChanged} onError={onError} />
      )}
      {asking ? <ToolFolders key={asking.id} repoId={asking.id} folders={asking.toolFolders ?? []} editing /> : null}
      {kind === "stopped" ? <StoppedMoves item={item} titleOf={titleOf} onChanged={onChanged} onError={onError} /> : null}
    </div>
  );
}

/** The moves the workflow allows from where the stopped task stands. */
function StoppedMoves({
  item,
  titleOf,
  onChanged,
  onError,
}: {
  item: InboxItem;
  titleOf: (status: string) => string;
  onChanged: () => void | Promise<void>;
  onError: (message: string) => void;
}) {
  const [busy, setBusy] = useState(false);
  const { issue } = item;
  const moves = (issue.moves ?? []).filter((status) => status !== issue.status);

  async function move(status: string) {
    setBusy(true);
    try {
      await moveIssue(issue.id, status);
      await onChanged();
    } catch (cause) {
      onError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
    }
  }

  // A parent's status follows from its sub-tasks: workflow moves never apply to it.
  if (moves.length === 0) return issue.subTasks?.length ? null : <p className="muted small">The workflow declares no moves from here.</p>;
  return (
    <div className="inbox-task-moves">
      {moves.map((status) => (
        <button key={status} type="button" className="btn" disabled={busy} onClick={() => void move(status)}>
          Move to {titleOf(status)}
        </button>
      ))}
    </div>
  );
}

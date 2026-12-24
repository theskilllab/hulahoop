import { useCallback, useEffect, useRef, useState } from "react";
import { IssueGoneError, loadIssueDetail, type Issue } from "./api";
import { concerns, touches, useReloadOnChange } from "./changes";

/** The tables behind what one open task draws. */
const TASK_TABLES = [
  "issues",
  "issue_events",
  "comments",
  "runs",
  "reviews",
  "approvals",
  "artifacts",
  "artifact_files",
  "milestones",
  "pull_requests",
  "decisions",
  "issue_links",
  "mcp_calls",
];

/**
 * One task with everything the detail view draws, kept fresh while it is open.
 * The board only carries summaries; this is the one place the full task loads.
 * `goneId` is the id whose load found the task deleted, so the caller can drop
 * what it keeps for that task; it is an id, not a flag, because it must never
 * be mistaken for the task opened next.
 */
export function useIssueDetail(id: string | null) {
  const [issue, setIssue] = useState<Issue | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [goneId, setGoneId] = useState<string | null>(null);
  const current = useRef(id);
  current.current = id;
  // Only the newest request may land: a poll that started before a save must
  // not paint the old values back over the reload that follows the save.
  const latest = useRef(0);

  const reload = useCallback(async () => {
    const wanted = current.current;
    if (!wanted) return;
    const ticket = ++latest.current;
    try {
      const next = await loadIssueDetail(wanted);
      if (ticket !== latest.current || current.current !== wanted) return;
      setIssue(next);
      setError(null);
      setGoneId(null);
    } catch (cause) {
      if (ticket !== latest.current || current.current !== wanted) return;
      // A task deleted while open must not keep looking editable: every action
      // on it would fail. Other errors (a dropped connection) keep the last copy.
      if (cause instanceof IssueGoneError) {
        setIssue(null);
        setGoneId(wanted);
      }
      setError(cause instanceof Error ? cause.message : String(cause));
    }
  }, []);

  useEffect(() => {
    setIssue((previous) => (previous && previous.id === id ? previous : null));
    setError(null);
    setGoneId(null);
    if (!id) return;
    void reload();
  }, [id, reload]);

  // After the first load, the task reloads when the server says one of its rows
  // changed: a change that names tasks must name this one.
  useReloadOnChange(
    reload,
    (change) => Boolean(id) && touches(change, TASK_TABLES) && concerns(change.issueIds, id as string),
    Boolean(id),
  );

  return { issue, error, reload, goneId };
}

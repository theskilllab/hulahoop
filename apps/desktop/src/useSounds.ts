import { useEffect, useRef } from "react";
import type { IssueSummary } from "./api";
import { loadIssueStatus } from "./issueStatus";
import { changeBetween, playSound, seenIn, soundFor, soundsOn, type Change, type Seen } from "./sounds";

interface Props {
  /** The workspace whose list `issues` is; null while connecting, signed out or switching. */
  workspaceId: string | null;
  issues: IssueSummary[];
  /** The Inbox screen is on screen. */
  onInbox: boolean;
}

/** True when a task reached Done: seen in the list, or asked of the server for a task that left it. */
async function reachedDone(change: Change): Promise<boolean> {
  if (change.done) return true;
  if (change.gone.length === 0) return false;
  const statuses = await Promise.all(change.gone.map((id) => loadIssueStatus(id).catch(() => null)));
  return statuses.includes("done");
}

/**
 * Plays the Inbox and Done sounds as the task list changes. The first list of
 * a workspace only sets what later lists are compared with, so loading the app
 * or switching workspace plays nothing.
 */
export function useSounds({ workspaceId, issues, onInbox }: Props): void {
  const baseline = useRef<{ workspaceId: string; seen: Seen } | null>(null);
  const watchingInbox = useRef(onInbox);

  useEffect(() => {
    watchingInbox.current = onInbox;
  }, [onInbox]);

  useEffect(() => {
    if (!workspaceId) {
      baseline.current = null;
      return;
    }
    const last = baseline.current;
    // Stored before any lookup, so the next list is compared with this one even while a lookup waits.
    baseline.current = { workspaceId, seen: seenIn(issues) };
    if (last?.workspaceId !== workspaceId || !soundsOn()) return;
    const change = changeBetween(last.seen, issues);
    void reachedDone(change).then((done) => {
      // `hasFocus` is false while the window is hidden or another app is in front.
      const watching = watchingInbox.current && document.hasFocus();
      const sound = soundFor({ on: true, inboxUp: change.inboxUp, done, watchingInbox: watching });
      if (sound) playSound(sound);
    });
  }, [workspaceId, issues]);
}

import { useState } from "react";
import type { TaskLoad } from "../taskLoad";

type Props = {
  load: Exclude<TaskLoad, { state: "ready" }>;
  onRetry?: () => Promise<void> | void;
};

/** What the task board draws until the workspace's list has landed: loading, or a failure with a retry. */
export default function TaskLoadState({ load, onRetry }: Props) {
  const [busy, setBusy] = useState(false);

  async function retry() {
    setBusy(true);
    try {
      await onRetry?.();
    } finally {
      setBusy(false);
    }
  }

  if (load.state === "loading") {
    return (
      <div className="empty" role="status">
        <strong>Loading tasks…</strong>
      </div>
    );
  }
  return (
    <div className="empty" role="alert">
      <strong>Could not load tasks</strong>
      <span>{load.message}</span>
      <button type="button" disabled={busy} onClick={() => void retry()}>
        Try again
      </button>
    </div>
  );
}

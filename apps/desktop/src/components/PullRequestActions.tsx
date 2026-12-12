import { useRef, useState } from "react";
import type { PullRequest } from "../api";
import { rerunFailedChecks, updatePullRequestBranch } from "../pullActionsApi";
import "./PullRequestActions.css";

type ActionPullRequest = Pick<PullRequest, "repoId" | "number" | "baseRef" | "canRerunChecks" | "canUpdateBranch" | "upkeepBlockedReason">;

type Action = "rerun" | "update";

/**
 * "Re-run failed checks" and "Update from {base}", each shown only when the server says it can be taken.
 * A fragment, so the buttons join the owner's wrapping row.
 */
export default function PullRequestActions({
  pr,
  onChanged,
  showToast,
  disabled = false,
}: {
  pr: ActionPullRequest;
  onChanged: (next: PullRequest) => void;
  showToast: (text: string) => void;
  disabled?: boolean;
}) {
  const [busy, setBusy] = useState<Action | null>(null);
  const [refusal, setRefusal] = useState<string | null>(null);
  // One request at a time: a second press must not reach GitHub before the first is answered.
  const inFlight = useRef(false);

  if (!pr.canRerunChecks && !pr.canUpdateBranch) return null;

  async function press(action: Action) {
    if (inFlight.current) return;
    inFlight.current = true;
    setBusy(action);
    setRefusal(null);
    try {
      const next = action === "rerun" ? await rerunFailedChecks(pr.repoId, pr.number) : await updatePullRequestBranch(pr.repoId, pr.number);
      showToast(action === "rerun" ? "Checks are running again" : `Updated from ${pr.baseRef}`);
      onChanged(next);
    } catch (cause) {
      setRefusal(cause instanceof Error ? cause.message : String(cause));
    } finally {
      inFlight.current = false;
      setBusy(null);
    }
  }

  const off = disabled || busy !== null || pr.upkeepBlockedReason !== null;
  const title = pr.upkeepBlockedReason ?? undefined;
  return (
    <>
      {pr.canRerunChecks ? (
        <button type="button" className="btn" disabled={off} title={title} onClick={() => void press("rerun")}>
          {busy === "rerun" ? "Re-running…" : "Re-run failed checks"}
        </button>
      ) : null}
      {pr.canUpdateBranch ? (
        <button type="button" className="btn" disabled={off} title={title} onClick={() => void press("update")}>
          {busy === "update" ? "Updating…" : `Update from ${pr.baseRef}`}
        </button>
      ) : null}
      {refusal ? (
        <p className="error pr-upkeep-refusal" role="alert">
          {refusal}
        </p>
      ) : null}
    </>
  );
}

import { useMemo } from "react";
import { useRunDiff } from "../ws";
import DiffView from "./DiffView";
import { parseGitDiff, totals } from "./diff";
import { Stat } from "./PullRequestChips";

/** The run's working diff as the agent writes it. */
export default function LiveDiff({ runId }: { runId: string }) {
  const { patch, live, updatedAt, error, reconnecting } = useRunDiff(runId);
  const files = useMemo(() => parseGitDiff(patch), [patch]);
  const sum = totals(files);
  return (
    <>
      <div className="pr-filesbar">
        <span className="field-label">Live diff · {files.length}</span>
        <Stat additions={sum.additions} deletions={sum.deletions} />
        <span className={live && updatedAt && !reconnecting ? "chip ok pr-live" : "chip pr-live"} role="status">
          {live && updatedAt && !reconnecting ? <span className="pulse" aria-hidden="true" /> : null}
          {reconnecting
            ? "Reconnecting…"
            : !updatedAt
              ? error
                ? "Not connected"
                : "Connecting…"
              : live
                ? "Live"
                : "Run finished"}
        </span>
      </div>
      <div className="pr-body" aria-live="off">
        {error ? (
          <p className="error" role="alert">
            {error}
          </p>
        ) : updatedAt ? (
          <DiffView files={files} empty="The agent has not changed any files yet" />
        ) : (
          <div className="pr-skel" aria-busy="true" />
        )}
      </div>
    </>
  );
}

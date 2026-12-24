import { useState } from "react";
import { gql, type Issue } from "../api";
import { isLiveRun } from "./TaskBits";

/** What to say once an action is saved; a function when the words depend on what the action returned. */
export type Saved = string | (() => string);
/** Runs an action under a label, refreshes the task, and resolves to whether the action went through. */
export type RunAction = (label: string, action: () => Promise<unknown>, saved?: Saved) => Promise<boolean>;

/** The lifecycle buttons the old detail view had, kept with the same rules. */
export default function Actions({ issue, busy, run }: { issue: Issue; busy: string | null; run: RunAction }) {
  const [sendBack, setSendBack] = useState(false);
  const [changes, setChanges] = useState("");
  const [abandoning, setAbandoning] = useState(false);
  const [reason, setReason] = useState("");
  const live = issue.currentRun && isLiveRun(issue.currentRun.status) ? issue.currentRun : null;
  // The server lists reviews newest first; the newest is the one that counts.
  const verdict = issue.reviews[0];
  const disabled = busy !== null;
  const limit = issue.runLimit ?? 0;
  const capped = limit > 0 && (issue.runsSinceCap ?? 0) >= limit && !live;

  return (
    <div className="tpage-actions">
      {capped ? (
        <div className="tpage-form" role="status">
          <p className="small">
            This task has used <strong>{issue.runsSinceCap} of {limit} runs</strong>. No agent starts until you allow more.
            {(issue.runsExcludedFromCap ?? 0) > 0 &&
              ` ${issue.runsExcludedFromCap} runs were not counted (cancelled by a person, or lost to the runner or server).`}
          </p>
          <button
            type="button"
            className="primary"
            disabled={disabled}
            onClick={() =>
              void run(
                "runcap",
                () => gql(`mutation ($id: UUID!) { clearRunCap(issueId: $id) { id status } }`, { id: issue.id }),
                `Allowed ${limit} more runs`,
              )
            }
          >
            Allow {limit} more runs
          </button>
        </div>
      ) : null}
      {issue.status === "backlog" ? (
        <button
          type="button"
          className="secondary"
          disabled={disabled}
          onClick={() =>
            void run("plan", () => gql(`mutation ($id: UUID!) { planIssue(issueId: $id, planned: true) { id status } }`, { id: issue.id }), "Moved to To do")
          }
        >
          Move to To do
        </button>
      ) : null}
      {live ? (
        <button
          type="button"
          className="danger"
          disabled={disabled}
          onClick={() =>
            void run("cancel", () => gql(`mutation ($runId: UUID!) { cancelRun(runId: $runId) { id status } }`, { runId: live.id }), "Run cancelled")
          }
        >
          Cancel the run
        </button>
      ) : null}
      {issue.status === "in_review" ? (
        <>
          {verdict ? (
            <p className="small">
              Reviewer: <strong>{verdict.verdict.replace(/_/g, " ")}</strong>
            </p>
          ) : null}
          <button
            type="button"
            className="primary"
            disabled={disabled}
            onClick={() => void run("merge", () => gql(`mutation ($id: UUID!) { mergeIssue(issueId: $id) { id status } }`, { id: issue.id }), "Marked merged")}
          >
            The pull request merged
          </button>
          {sendBack ? (
            <div className="tpage-form">
              <textarea rows={3} aria-label="What should change" placeholder="What should change?" value={changes} onChange={(event) => setChanges(event.target.value)} />
              <div className="row end">
                <button type="button" className="ghost" onClick={() => setSendBack(false)}>
                  Cancel
                </button>
                <button
                  type="button"
                  className="secondary"
                  disabled={disabled || !changes.trim()}
                  onClick={() =>
                    void run(
                      "changes",
                      async () => {
                        await gql(`mutation ($id: UUID!, $body: String!) { requestChanges(issueId: $id, body: $body) { id status } }`, {
                          id: issue.id,
                          body: changes.trim(),
                        });
                        setChanges("");
                        setSendBack(false);
                      },
                      "Sent back",
                    )
                  }
                >
                  Send it back
                </button>
              </div>
            </div>
          ) : (
            <button type="button" className="secondary" disabled={disabled} onClick={() => setSendBack(true)}>
              Send it back
            </button>
          )}
        </>
      ) : null}
      {issue.status === "done" || issue.status === "cancelled" ? (
        <button
          type="button"
          className="secondary"
          disabled={disabled}
          onClick={() => void run("reopen", () => gql(`mutation ($id: UUID!) { reopenIssue(issueId: $id) { id status } }`, { id: issue.id }), "Reopened")}
        >
          Reopen
        </button>
      ) : abandoning ? (
        <div className="tpage-form">
          <textarea rows={2} aria-label="Why abandon it" placeholder="Why stop work on this task?" value={reason} onChange={(event) => setReason(event.target.value)} />
          <div className="row end">
            <button type="button" className="ghost" onClick={() => setAbandoning(false)}>
              Keep it
            </button>
            <button
              type="button"
              className="danger"
              disabled={disabled || !reason.trim()}
              onClick={() =>
                void run(
                  "abandon",
                  async () => {
                    await gql(`mutation ($id: UUID!, $reason: String!) { abandonIssue(issueId: $id, reason: $reason) { id status } }`, {
                      id: issue.id,
                      reason: reason.trim(),
                    });
                    setReason("");
                    setAbandoning(false);
                  },
                  "Abandoned",
                )
              }
            >
              Abandon
            </button>
          </div>
        </div>
      ) : (
        <button type="button" className="link danger-link" disabled={disabled} onClick={() => setAbandoning(true)}>
          Abandon this task…
        </button>
      )}
    </div>
  );
}

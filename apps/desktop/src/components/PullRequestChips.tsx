import type { CiState, PullRequest } from "../api";
import Icon from "../Icon";

/** `12 min`, `3 h`, `5 d`: how long ago, as the list shows it. */
export function age(iso: string, now = Date.now()): string {
  const minutes = Math.max(0, Math.round((now - new Date(iso).getTime()) / 60_000));
  if (!Number.isFinite(minutes)) return "";
  if (minutes < 1) return "just now";
  if (minutes < 60) return `${minutes} min`;
  const hours = Math.round(minutes / 60);
  if (hours < 24) return `${hours} h`;
  return `${Math.round(hours / 24)} d`;
}

export function ordinal(n: number): string {
  const tens = n % 100;
  if (tens >= 11 && tens <= 13) return `${n}th`;
  switch (n % 10) {
    case 1:
      return `${n}st`;
    case 2:
      return `${n}nd`;
    case 3:
      return `${n}rd`;
    default:
      return `${n}th`;
  }
}

/** The class the pull request icon takes for its state. */
export function stateClass(pr: PullRequest): string {
  if (pr.merged) return "merged";
  if (pr.state === "closed") return "closed";
  return pr.draft ? "draft" : "open";
}

export function ReviewChip({ pr }: { pr: PullRequest }) {
  if (pr.merged || pr.reviewState === "MERGED") return <span className="chip info">Merged</span>;
  if (pr.state === "closed" || pr.reviewState === "CLOSED") return <span className="chip">Closed</span>;
  switch (pr.reviewState) {
    case "DRAFT":
      return <span className="chip">Draft</span>;
    case "REVIEW_REQUESTED": {
      if (pr.changesRequested === 0) return <span className="chip warn">Review requested</span>;
      const round = pr.changesRequested + 1;
      const times = pr.changesRequested === 1 ? "once" : `${pr.changesRequested} times`;
      // Three rounds in, the back-and-forth usually says the task was unclear.
      return (
        <span className={round >= 3 ? "chip bad" : "chip warn"} title={`Sent back for changes ${times}; updated since`}>
          Review requested · {ordinal(round)} round
        </span>
      );
    }
    case "APPROVED":
      return (
        <span className="chip ok">
          <Icon name="check" size={12} />
          Approved
        </span>
      );
    case "CHANGES_REQUESTED":
      return <span className="chip bad">Changes requested</span>;
    default:
      return null;
  }
}

export function CiChip({ state }: { state: CiState }) {
  switch (state) {
    case "PASSING":
      return (
        <span className="chip ok">
          <Icon name="check" size={12} />
          CI passing
        </span>
      );
    case "FAILING":
      return (
        <span className="chip bad">
          <Icon name="close" size={12} />
          CI failing
        </span>
      );
    case "RUNNING":
      return <span className="chip warn">CI running</span>;
    default:
      return null;
  }
}

/** Whether an open pull request has conflicts with its base branch, as GitHub's check last said. */
export function conflicting(pr: PullRequest): boolean {
  return open(pr) && pr.mergeable === "CONFLICTING";
}

/** Whether a merge left this pull request's conflict answer stale and GitHub has not given a new one yet. */
export function checkingConflicts(pr: PullRequest): boolean {
  return open(pr) && pr.mergeable === "CHECKING";
}

/** Why Approve and Merge wait while the conflict check is open; the server gives the same sentence. */
export function checkingReason(pr: PullRequest): string {
  return `Checking for conflicts with ${pr.baseRef}…`;
}

function open(pr: PullRequest): boolean {
  return !pr.merged && pr.state === "open";
}

export function ConflictChip({ pr }: { pr: PullRequest }) {
  if (!open(pr)) return null;
  switch (pr.mergeable) {
    case "CONFLICTING":
      return (
        <span className="chip bad" title={`Conflicts with ${pr.baseRef}`}>
          <Icon name="alert" size={12} />
          Conflicts
        </span>
      );
    case "CHECKING":
      return <span className="chip">Checking for conflicts…</span>;
    case "UNCONFIRMED":
      return (
        <span className="chip warn" title={`GitHub has not said whether this conflicts with ${pr.baseRef}`}>
          Conflicts not confirmed
        </span>
      );
    default:
      return null;
  }
}

/** The pane's line about the conflict check, under the branch; nothing when it is clean or unknown. */
export function ConflictLine({ pr }: { pr: PullRequest }) {
  if (!open(pr)) return null;
  switch (pr.mergeable) {
    case "CONFLICTING":
      return (
        <p className="pr-conflict" role="status">
          <Icon name="alert" size={14} />
          This branch has conflicts with {pr.baseRef} that must be resolved.
        </p>
      );
    case "CHECKING":
      return (
        <p className="pr-why small" role="status">
          {checkingReason(pr)}
        </p>
      );
    case "UNCONFIRMED":
      return (
        <p className="pr-why small" role="status">
          The conflict check with {pr.baseRef} could not be confirmed. GitHub will refuse the merge if the branch conflicts.
        </p>
      );
    default:
      return null;
  }
}

/** Lines added and removed, as the files bar shows them. */
export function Stat({ additions, deletions }: { additions: number; deletions: number }) {
  return (
    <span className="mono diff-stat" aria-label={`${additions} added, ${deletions} removed`}>
      <span className="diff-plus">+{additions}</span> <span className="diff-minus">−{deletions}</span>
    </span>
  );
}

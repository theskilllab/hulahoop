import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  addPullRequestComment,
  deletePullRequestBranch,
  deletePullRequestComment,
  loadPullRequest,
  mergePullRequest,
  reviewPullRequest,
  type MergeMethod,
  type PullRequest,
  type PullRequestDetail,
  type ReviewEvent,
} from "../api";
import Icon from "../Icon";
import DiffView, { type CommentAnchor } from "./DiffView";
import { filesFromGithub, totals } from "./diff";
import LiveDiff from "./LiveDiff";
import MergeButton from "./MergeButton";
import PullRequestActions from "./PullRequestActions";
import { CiChip, ConflictLine, ReviewChip, Stat, age, checkingConflicts, checkingReason, conflicting, stateClass } from "./PullRequestChips";
import ReviewBox from "./ReviewBox";
import { plural } from "./TaskBits";

const reason = (cause: unknown) => String(cause instanceof Error ? cause.message : cause);

const NO_TOKEN = "Add your GitHub token in Settings → Personal";

/** One pull request: its state, checks and diff, with the review and merge actions. */
export default function PullRequestPane({
  pr,
  onOpenTask,
  onOpenSettings,
  onChanged,
  showToast,
  onBack,
}: {
  pr: PullRequest;
  onOpenTask: (id: string) => void;
  /** Settings → Personal; without it (a phone) the reasons are shown with no link. */
  onOpenSettings?: () => void;
  onChanged: (next?: PullRequest) => void;
  showToast: (text: string, bad?: boolean) => void;
  /** Back to the list, on narrow windows; without it there is no Back button. */
  onBack?: () => void;
}) {
  const [detail, setDetail] = useState<PullRequestDetail | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  // The run being watched, kept after the list stops naming it so "Run finished" and the final diff still show.
  const [watchRun, setWatchRun] = useState<string | null>(null);
  const [feedback, setFeedback] = useState(false);
  const [busy, setBusy] = useState<"approve" | "changes" | "merge" | "branch" | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [method, setMethod] = useState<MergeMethod | null>(null);
  // Only the newest load may land: an older one would bring back comments a review already sent.
  const loadTicket = useRef(0);
  // One review or merge at a time, whoever asks: a second Send must not reach GitHub twice.
  const inFlight = useRef(false);

  const load = useCallback(async () => {
    const mine = ++loadTicket.current;
    try {
      const next = await loadPullRequest(pr.repoId, pr.number);
      if (mine !== loadTicket.current) return;
      setDetail(next);
      setLoadError(next ? null : "GitHub no longer has this pull request.");
    } catch (cause) {
      if (mine === loadTicket.current) setLoadError(reason(cause));
    }
  }, [pr.repoId, pr.number]);

  // Again whenever the list sees the pull request move. CI finishing, a review landing and a conflict appearing do
  // not always move `updatedAt`, so a change in any of the list's checks reloads it too; otherwise the merge button
  // kept saying "CI is still running" until the app was reopened.
  useEffect(() => {
    void load();
  }, [load, pr.updatedAt, pr.headSha, pr.merged, pr.mergeable, pr.ciState, pr.reviewState, pr.changesRequested]);

  const files = useMemo(() => (detail ? filesFromGithub(detail.files) : []), [detail]);
  const sum = useMemo(() => totals(files), [files]);
  const pending = detail ? detail.comments.filter((comment) => comment.pending && !comment.onlyInHulahoop).length : 0;
  const methods = detail?.mergeMethods ?? [];
  const chosen: MergeMethod | null =
    method && methods.includes(method) ? method : detail?.lastMergeMethod && methods.includes(detail.lastMergeMethod) ? detail.lastMergeMethod : methods[0] ?? null;
  const open = !pr.merged && pr.state !== "closed";
  // A draft is read and watched, never reviewed or merged from here.
  const reviewable = open && !pr.draft;
  const liveRunId = pr.liveRun?.id ?? null;
  // The live check when the detail has loaded, the list's until then; the list's "checking" wins over an older detail.
  const shown = { ...pr, mergeable: detail && pr.mergeable !== "CHECKING" ? detail.pullRequest.mergeable : pr.mergeable };
  const checking = checkingConflicts(shown);
  const holdWhy = checking ? checkingReason(pr) : "";
  const canReview = Boolean(detail?.canReview);
  const canApprove = canReview && Boolean(detail?.canApprove) && !checking;
  const canMerge = Boolean(detail?.canMerge) && chosen !== null && !checking;
  const reviewWhy = detail && !detail.canReview ? detail.reviewBlockedReason ?? "" : "";
  const approveWhy = reviewWhy || holdWhy || (detail && !detail.canApprove ? detail.approveBlockedReason ?? "" : "");
  const mergeWhy = holdWhy || (detail && !detail.canMerge ? detail.mergeBlockedReason ?? "" : "");
  // The conflict and the check have their own line below the branch, so the reasons do not say them twice.
  const lined = (why: string) => why === checkingReason(pr) || (conflicting(shown) && why.startsWith("This branch has conflicts"));
  const reasons = [...new Set([reviewWhy, approveWhy, mergeWhy].filter((why) => why && !lined(why)))];
  const task = pr.issue;

  async function review(event: ReviewEvent, note: string | null) {
    if (inFlight.current) return false;
    inFlight.current = true;
    setBusy(event === "APPROVE" ? "approve" : "changes");
    setActionError(null);
    const count = pending;
    try {
      const next = await reviewPullRequest(pr.repoId, pr.number, event, note);
      // A load started before the review would show the sent comments as pending again.
      loadTicket.current += 1;
      setDetail(next);
      setLoadError(null);
      setFeedback(false);
      const tail = count > 0 ? ` · ${plural(count, "comment")}` : "";
      showToast(event === "APPROVE" ? `Approved #${pr.number}${tail}` : `Requested changes on #${pr.number}${tail}`);
      onChanged(next.pullRequest);
      return true;
    } catch (cause) {
      setActionError(reason(cause));
      return false;
    } finally {
      inFlight.current = false;
      setBusy(null);
    }
  }

  async function merge() {
    if (!chosen || inFlight.current) return;
    inFlight.current = true;
    setBusy("merge");
    setActionError(null);
    try {
      // The head whose diff is on screen; the list's copy only when the detail has not loaded.
      const merged = await mergePullRequest(pr.repoId, pr.number, chosen, detail?.pullRequest.headSha ?? pr.headSha);
      // Only a task the merge moved to Done is announced as closed.
      const task = merged.issue;
      showToast(task?.status === "done" ? `Merged #${pr.number} and closed ${task.key}` : `Merged #${pr.number}`);
      // The merged pull request moves (merged, updatedAt), and the effect above reloads it once.
      onChanged(merged);
    } catch (cause) {
      setActionError(reason(cause));
    } finally {
      inFlight.current = false;
      setBusy(null);
    }
  }

  async function deleteBranch() {
    if (inFlight.current) return;
    inFlight.current = true;
    setBusy("branch");
    setActionError(null);
    try {
      const next = await deletePullRequestBranch(pr.repoId, pr.number);
      loadTicket.current += 1;
      setDetail(next);
      setLoadError(null);
      showToast(`Deleted branch ${pr.headRef}`);
      onChanged(next.pullRequest);
    } catch (cause) {
      setActionError(reason(cause));
    } finally {
      inFlight.current = false;
      setBusy(null);
    }
  }

  const { repoId, number } = pr;
  const addComment = useCallback(
    async (anchor: CommentAnchor, body: string) => {
      const saved = await addPullRequestComment({ repoId, number, ...anchor, body });
      // A load started before the save would drop the new comment.
      loadTicket.current += 1;
      setDetail((current) => (current ? { ...current, comments: [...current.comments, saved] } : current));
      showToast(saved.onlyInHulahoop ? "Comment saved in Hulahoop" : "Comment added");
    },
    [repoId, number, showToast],
  );

  const deleteComment = useCallback(async (id: string) => {
    await deletePullRequestComment(id);
    loadTicket.current += 1;
    setDetail((current) => (current ? { ...current, comments: current.comments.filter((comment) => comment.id !== id) } : current));
  }, []);

  return (
    <div className="pr-pane">
      <div className="pr-head">
        <div className="od-row pr-titlerow">
          <span className={`pr-icon ${stateClass(pr)}`} aria-hidden="true">
            <Icon name="pr" size={18} />
          </span>
          <h2 className="od-fill">
            {pr.title} <span className="muted pr-number">#{pr.number}</span>
          </h2>
        </div>
        <div className="pr-cluster">
          <ReviewChip pr={pr} />
          {pr.merged ? null : <CiChip state={pr.ciState} />}
          <span className="chip">{pr.repoName}</span>
          {task ? (
            <button type="button" className="chip info" title={task.title} onClick={() => onOpenTask(task.id)}>
              {task.key}
            </button>
          ) : null}
          <span className="muted pr-by">
            by {pr.authorLogin}
            {pr.byAgent ? " · agent" : ""} · {age(pr.createdAt)}
          </span>
        </div>
        <div className="pr-branch muted mono" title="Head branch into base branch">
          <Icon name="branch" size={12} />
          {pr.headRef} → {pr.baseRef}
        </div>
        <ConflictLine pr={shown} />
        <div className="pr-cluster pr-actions">
          <a className="btn" href={pr.url} target="_blank" rel="noreferrer">
            Open on GitHub
          </a>
          {pr.merged && detail?.canDeleteBranch ? (
            <button
              type="button"
              className="link pr-delete-branch"
              disabled={busy !== null}
              title={`Delete ${pr.headRef} on GitHub`}
              onClick={() => void deleteBranch()}
            >
              {busy === "branch" ? "Deleting branch…" : "Delete branch"}
            </button>
          ) : null}
          {liveRunId || watchRun ? (
            <button
              type="button"
              className="btn"
              aria-pressed={watchRun !== null}
              onClick={() => setWatchRun((current) => (current ? null : liveRunId))}
            >
              <Icon name="bot" size={14} />
              {watchRun ? "Show files" : "Watch live"}
            </button>
          ) : null}
          {open ? <PullRequestActions pr={pr} onChanged={onChanged} showToast={showToast} disabled={busy !== null} /> : null}
          {reviewable && detail ? (
            <>
              <button
                type="button"
                className="btn"
                aria-expanded={feedback}
                disabled={!canReview || busy !== null}
                title={reviewWhy || undefined}
                onClick={() => setFeedback(true)}
              >
                <Icon name="msg" size={14} />
                {pending > 0 ? `Request changes (${pending})` : "Request changes"}
              </button>
              <button
                type="button"
                className="btn"
                disabled={!canApprove || busy !== null}
                title={approveWhy || undefined}
                onClick={() => void review("APPROVE", null)}
              >
                <Icon name="check" size={14} />
                {busy === "approve" ? "Approving…" : "Approve"}
              </button>
              <MergeButton
                methods={methods}
                chosen={chosen}
                onChoose={setMethod}
                disabled={!canMerge || busy !== null}
                busy={busy === "merge"}
                title={mergeWhy}
                onMerge={() => void merge()}
              />
            </>
          ) : null}
          {onBack ? (
            <button type="button" className="btn prback" onClick={onBack}>
              Back
            </button>
          ) : null}
        </div>
        {reviewable && reasons.length > 0 ? (
          <p className="pr-why small">
            {reasons.join(" · ")}
            {reasons.includes(NO_TOKEN) && onOpenSettings ? (
              <>
                {" "}
                <button type="button" className="link" onClick={onOpenSettings}>
                  Open Settings
                </button>
              </>
            ) : null}
          </p>
        ) : null}
        {reviewable && pr.ciState === "FAILING" && !/\bCI\b/.test(mergeWhy) ? (
          <p className="pr-why small">CI is failing on this pull request. You can review it, but merging is blocked until checks pass.</p>
        ) : null}
        {actionError ? (
          <p className="error" role="alert">
            {actionError}
          </p>
        ) : null}
      </div>

      {feedback && detail ? (
        <ReviewBox
          pending={pending}
          busy={busy === "changes"}
          onCancel={() => setFeedback(false)}
          onSend={(note) => review("REQUEST_CHANGES", note)}
        />
      ) : null}

      {watchRun ? (
        <LiveDiff runId={watchRun} />
      ) : (
        <>
          <div className="pr-filesbar">
            <span className="field-label">Files changed · {detail ? files.length : pr.changedFiles}</span>
            <Stat additions={detail ? sum.additions : pr.additions} deletions={detail ? sum.deletions : pr.deletions} />
          </div>
          <div className="pr-body">
            {detail ? (
              <>
                {loadError ? (
                  // A failed background reload keeps what was loaded, and any comment being typed.
                  <p className="error" role="alert">
                    Could not refresh this pull request: {loadError}
                  </p>
                ) : null}
                <DiffView
                  // A new push moves the lines: open comment boxes close rather than land on another line.
                  key={detail.pullRequest.headSha}
                  files={files}
                  comments={detail.comments}
                  onAddComment={open ? addComment : undefined}
                  onDeleteComment={deleteComment}
                />
              </>
            ) : loadError ? (
              <p className="error" role="alert">
                {loadError}
              </p>
            ) : (
              <div className="pr-skel" aria-busy="true" />
            )}
          </div>
        </>
      )}
    </div>
  );
}

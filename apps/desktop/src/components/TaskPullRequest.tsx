import type { IssuePullRequest } from "../api";
import PullRequestActions from "./PullRequestActions";
import { CiChip } from "./PullRequestChips";
import "./TaskPullRequest.css";

/**
 * The task's pull request in its "Pull request" row: CI and the upkeep buttons.
 * `onDone` gets the sentence to show; the owner reloads the task, which brings the new row.
 */
export default function TaskPullRequest({
  pullRequest,
  onDone,
}: {
  pullRequest: IssuePullRequest | null | undefined;
  onDone: (said: string) => void;
}) {
  if (!pullRequest) return null;
  return (
    <div className="task-pr-row">
      {pullRequest.merged ? null : <CiChip state={pullRequest.ciState} />}
      <PullRequestActions pr={pullRequest} showToast={onDone} onChanged={() => {}} />
    </div>
  );
}

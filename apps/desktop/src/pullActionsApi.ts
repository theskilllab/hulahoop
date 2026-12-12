import { gql, PULL_REQUEST_FIELDS, type PullRequest } from "./api";

/** Runs the failed checks of the pull request's newest commit again; returns the row after. */
export async function rerunFailedChecks(repoId: string, number: number): Promise<PullRequest> {
  const data = await gql<{ rerunFailedChecks: PullRequest }>(
    `mutation ($repoId: UUID!, $number: Int!) { rerunFailedChecks(repoId: $repoId, number: $number) { ${PULL_REQUEST_FIELDS} } }`,
    { repoId, number },
  );
  return data.rerunFailedChecks;
}

/** Brings the pull request's branch up to date with its base; returns the row after. */
export async function updatePullRequestBranch(repoId: string, number: number): Promise<PullRequest> {
  const data = await gql<{ updatePullRequestBranch: PullRequest }>(
    `mutation ($repoId: UUID!, $number: Int!) { updatePullRequestBranch(repoId: $repoId, number: $number) { ${PULL_REQUEST_FIELDS} } }`,
    { repoId, number },
  );
  return data.updatePullRequestBranch;
}

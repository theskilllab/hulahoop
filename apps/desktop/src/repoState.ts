import { gql } from "./api";

/** Whether GitHub says the repository `owner/name` has no commits yet. */
export async function githubRepoEmpty(fullName: string): Promise<boolean> {
  const data = await gql<{ githubRepoEmpty: boolean }>(`query ($fullName: String!) { githubRepoEmpty(fullName: $fullName) }`, {
    fullName,
  });
  return data.githubRepoEmpty;
}

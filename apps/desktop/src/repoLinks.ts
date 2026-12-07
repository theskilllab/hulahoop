import type { NewRepo } from "./api";

/** A repository in the project dialog: `id` is set once it exists on the server. */
export interface DraftRepo extends NewRepo {
  id?: string;
  /** Unlinked in this dialog; it stays listed, and Save unlinks it. Only a saved repository is ever removed. */
  removed?: boolean;
}

/**
 * Unlinks the entry at `index`. A saved repository stays in place, marked
 * removed, so the person can undo it before Save; one linked in this dialog
 * has nothing on the server to undo and is dropped.
 */
export function unlinkAt(repos: DraftRepo[], index: number): DraftRepo[] {
  if (repos[index]?.id === undefined) return repos.filter((_, at) => at !== index);
  return repos.map((repo, at) => (at === index ? { ...repo, removed: true } : repo));
}

/** Puts back the removed entry at `index`, with its id and every field it had. */
export function restoreAt(repos: DraftRepo[], index: number): DraftRepo[] {
  return repos.map((repo, at) => (at === index ? { ...repo, removed: false } : repo));
}

/**
 * Links `repo`. When the same url was removed in this dialog, that entry comes
 * back instead, so Save neither unlinks nor adds the repository.
 */
export function linkOrRestore(repos: DraftRepo[], repo: DraftRepo): DraftRepo[] {
  const index = repos.findIndex((entry) => entry.removed && entry.remoteUrl === repo.remoteUrl);
  return index === -1 ? [...repos, repo] : restoreAt(repos, index);
}

/** Whether `url` is linked and not removed. */
export function isLinked(repos: DraftRepo[], url: string): boolean {
  return repos.some((repo) => !repo.removed && repo.remoteUrl === url);
}

/** How many repositories stay linked after Save. */
export function linkedCount(repos: DraftRepo[]): number {
  return repos.filter((repo) => !repo.removed).length;
}

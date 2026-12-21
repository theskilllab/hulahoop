import { gql } from "./api";

/**
 * Every release request the app makes, and the app-side shapes they map to.
 * Components and hooks know only these types, so a change in the server's
 * fields is adapted here and nowhere else.
 */

/** Whether a stored release is still a draft. */
export type ReleaseState = "draft" | "published";

/** A release as a milestone's list shows it. */
export interface ReleaseRow {
  id: string;
  milestoneId: string;
  repoId: string;
  repoName: string;
  /** The tag name. */
  version: string;
  /** Null: GitHub shows the version. */
  name: string | null;
  state: ReleaseState;
  prerelease: boolean;
  /** The tasks its notes hold. */
  taskCount: number;
  /** When it was published, else when it was last saved. */
  date: string;
}

/**
 * Where a task's merge sits: in a release (linked when Hulahoop stores it),
 * merged and not released yet, or null when the task has no merge to place.
 */
export type IssueRelease =
  | { kind: "released"; version: string; releaseId: string | null; milestoneId: string | null }
  | { kind: "unreleased" }
  | null;

/** A finished task a release can hold. */
export interface ReleaseTask {
  issueId: string;
  key: string;
  title: string;
  /** The task's status, as its icon shows it. */
  status: string;
  /** The task's pull request, when it has one. */
  prNumber: number | null;
}

/**
 * Where the written notes for the ticked tasks stand. While none are ready the
 * server's notes are the plain lines; "none" means no writer is set up.
 */
export interface NotesWriting {
  state: "none" | "writing" | "ready" | "failed";
  /** The notes the server gives are the written text. */
  written: boolean;
  /** Why the writing failed. */
  reason: string | null;
  /** The ticked tasks the notes are written from. */
  taskCount: number;
}

/** What a new release on a repository would hold, as the server suggests it. */
export interface ReleasePreview {
  /** The suggested version; "" when the repository has no release yet. */
  version: string;
  /** The repository's base branch. */
  target: string;
  tasks: ReleaseTask[];
  /** The server's notes for the tasks not left out. */
  notes: string;
  writing: NotesWriting;
}

/** One stored release, as the sheet edits or shows it. */
export interface Release extends ReleaseRow {
  /** What was typed: a branch or a commit. */
  target: string;
  /** The commit the target meant when it was last saved. */
  targetCommit: string | null;
  tasks: ReleaseTask[];
  /** The ids of the tasks the notes leave out. */
  leftOut: string[];
  /** The stored notes, or the server's prefill when none are stored. */
  notes: string;
  notesEdited: boolean;
  writing: NotesWriting;
  /** The release's page on GitHub, once published. */
  url: string | null;
  /** Why the last publish was refused; set only on a draft. */
  publishError: string | null;
}

/** What the checks on a saved release's commit say. */
export interface CiLine {
  state: "passing" | "failing" | "running" | "none";
  /** The first failed check, while failing. */
  failedCheck: string | null;
  /** Why there is no answer, while "none". */
  problem: string | null;
}

/** A draft to save: without `id` a new one. */
export interface DraftInput {
  id?: string;
  milestoneId: string;
  repoId: string;
  version: string;
  name: string | null;
  target: string;
  prerelease: boolean;
  leftOut: string[];
  /** Null keeps the server's prefill. */
  notes: string | null;
}

interface ReleaseRowData {
  id: string;
  milestoneId: string;
  repo: { id: string; name: string };
  version: string;
  name: string | null;
  status: "DRAFT" | "PUBLISHED";
  prerelease: boolean;
  tasks: { leftOut: boolean }[];
  publishedAt: string | null;
  updatedAt: string;
}

const ROW_FIELDS = "id milestoneId repo { id name } version name status prerelease tasks { leftOut } publishedAt updatedAt";

function toRow(data: ReleaseRowData): ReleaseRow {
  return {
    id: data.id,
    milestoneId: data.milestoneId,
    repoId: data.repo.id,
    repoName: data.repo.name,
    version: data.version,
    name: data.name,
    state: data.status === "PUBLISHED" ? "published" : "draft",
    prerelease: data.prerelease,
    taskCount: data.tasks.filter((task) => !task.leftOut).length,
    date: data.publishedAt ?? data.updatedAt,
  };
}

/** The releases made from a milestone, newest first. */
export async function milestoneReleases(milestoneId: string): Promise<ReleaseRow[]> {
  const data = await gql<{ releases?: ReleaseRowData[] }>(
    `query ($milestoneId: ID!) { releases(milestoneId: $milestoneId) { ${ROW_FIELDS} } }`,
    { milestoneId },
  );
  return (data.releases ?? []).map(toRow);
}

interface RepoReleasesData {
  id: string;
  releases: {
    releases: { tag: string; tasks: { issue: { id: string } }[] }[];
    unreleased: { issue: { id: string } }[];
  };
}

/** The tag that brought the task, with its repository, or whether it is merged and waiting. */
function placeIn(repos: RepoReleasesData[], issueId: string): { repoId: string; version: string } | "unreleased" | null {
  const holds = (tasks: { issue: { id: string } }[]) => tasks.some((task) => task.issue.id === issueId);
  for (const repo of repos) {
    const tag = repo.releases.releases.find((release) => holds(release.tasks));
    if (tag) return { repoId: repo.id, version: tag.tag };
  }
  return repos.some((repo) => holds(repo.releases.unreleased)) ? "unreleased" : null;
}

/**
 * The stored release behind a tag. A task's release is looked for among its
 * own milestone's releases: the server links a release to a milestone, not to
 * a task, so a tag made elsewhere shows unlinked.
 */
async function storedRelease(milestoneId: string | null, repoId: string, version: string): Promise<string | null> {
  if (!milestoneId) return null;
  const rows = await milestoneReleases(milestoneId);
  const row = rows.find((entry) => entry.repoId === repoId && entry.version === version && entry.state === "published");
  return row?.id ?? null;
}

/** Which release brought a task, from its project's repositories. */
export async function issueRelease(issueId: string): Promise<IssueRelease> {
  const found = await gql<{ issue?: { projectId: string | null; milestoneId: string | null } | null }>(
    `query ($id: UUID!) { issue(id: $id) { projectId milestoneId } }`,
    { id: issueId },
  );
  const issue = found.issue;
  if (!issue?.projectId) return null;
  const data = await gql<{ repos?: RepoReleasesData[] }>(
    `query ($projectId: UUID!) { repos(projectId: $projectId) {
       id releases { releases { tag tasks { issue { id } } } unreleased { issue { id } } }
     } }`,
    { projectId: issue.projectId },
  );
  const place = placeIn(data.repos ?? [], issueId);
  if (place === null) return null;
  if (place === "unreleased") return { kind: "unreleased" };
  const releaseId = await storedRelease(issue.milestoneId, place.repoId, place.version);
  return { kind: "released", version: place.version, releaseId, milestoneId: releaseId ? issue.milestoneId : null };
}

interface WritingData {
  state: "NONE" | "WRITING" | "READY" | "FAILED";
  written: boolean;
  reason: string | null;
  taskCount: number;
}

const WRITING_FIELDS = "state written reason taskCount";

const toWriting = (data: WritingData): NotesWriting => ({
  state: data.state.toLowerCase() as NotesWriting["state"],
  written: data.written,
  reason: data.reason,
  taskCount: data.taskCount,
});

interface PreviewData {
  suggestedVersion: string | null;
  notes: string;
  notesWriting: WritingData;
  tasks: { issue: TaskData }[];
}

interface TaskData {
  id: string;
  key: string;
  title: string;
  status: string;
  prNumber: number | null;
}

const toTask = (issue: TaskData): ReleaseTask => ({
  issueId: issue.id,
  key: issue.key,
  title: issue.title,
  status: issue.status,
  prNumber: issue.prNumber,
});

/**
 * What a new release on the repository would hold at `target` (the base when
 * null), with the server's notes for the tasks not left out.
 */
export async function previewRelease(repoId: string, target: string | null, leftOut: string[]): Promise<ReleasePreview> {
  const data = await gql<{ repo: { baseBookmark: string; releasePreview: PreviewData } | null }>(
    `query ($id: UUID!, $commit: String, $leftOut: [ID!]) { repo(id: $id) {
       baseBookmark releasePreview(commit: $commit, leftOut: $leftOut) {
         suggestedVersion notes notesWriting { ${WRITING_FIELDS} } tasks { issue { id key title status prNumber } }
       }
     } }`,
    { id: repoId, commit: target, leftOut },
  );
  if (!data.repo) throw new Error("This repository is no longer linked.");
  const preview = data.repo.releasePreview;
  return {
    version: preview.suggestedVersion ?? "",
    target: data.repo.baseBookmark,
    tasks: preview.tasks.map((task) => toTask(task.issue)),
    notes: preview.notes,
    writing: toWriting(preview.notesWriting),
  };
}

interface ReleaseData extends Omit<ReleaseRowData, "tasks"> {
  target: string;
  targetCommit: string;
  notes: string;
  notesEdited: boolean;
  notesWriting: WritingData;
  githubUrl: string | null;
  publishError: string | null;
  tasks: { leftOut: boolean; issue: TaskData }[];
}

const RELEASE_FIELDS =
  "id milestoneId repo { id name } version name status prerelease publishedAt updatedAt target targetCommit notes notesEdited notesWriting { state written reason taskCount } githubUrl publishError tasks { leftOut issue { id key title status prNumber } }";

function toRelease(data: ReleaseData): Release {
  return {
    ...toRow(data),
    target: data.target,
    targetCommit: data.targetCommit,
    tasks: data.tasks.map((task) => toTask(task.issue)),
    leftOut: data.tasks.filter((task) => task.leftOut).map((task) => task.issue.id),
    notes: data.notes,
    notesEdited: data.notesEdited,
    writing: toWriting(data.notesWriting),
    url: data.githubUrl,
    publishError: data.publishError,
  };
}

/**
 * Asks the server to write the notes for the tasks not left out, as a preview
 * at `target` would hold them. Without `again` an existing writing for the same
 * tasks is answered as it is.
 */
export async function writeReleaseNotes(repoId: string, target: string | null, leftOut: string[], again: boolean): Promise<NotesWriting> {
  const data = await gql<{ writeReleaseNotes: WritingData }>(
    `mutation ($repoId: UUID!, $commit: String, $leftOut: [ID!], $again: Boolean) {
       writeReleaseNotes(repoId: $repoId, commit: $commit, leftOut: $leftOut, again: $again) { ${WRITING_FIELDS} }
     }`,
    { repoId, commit: target, leftOut, again },
  );
  return toWriting(data.writeReleaseNotes);
}

/** One stored release. */
export async function release(id: string): Promise<Release> {
  const data = await gql<{ release: ReleaseData | null }>(`query ($id: ID!) { release(id: $id) { ${RELEASE_FIELDS} } }`, { id });
  if (!data.release) throw new Error("This release no longer exists.");
  return toRelease(data.release);
}

/** Saves a draft: a new one without `id`. The repository of a saved draft stays. */
export async function saveReleaseDraft(input: DraftInput): Promise<Release> {
  const change = {
    version: input.version,
    target: input.target,
    prerelease: input.prerelease,
    leftOut: input.leftOut,
    notes: input.notes,
  };
  if (input.id) {
    const data = await gql<{ updateRelease: ReleaseData }>(
      `mutation ($id: ID!, $input: ReleaseChange!) { updateRelease(id: $id, input: $input) { ${RELEASE_FIELDS} } }`,
      // A blank name clears it; a null one would keep the old name.
      { id: input.id, input: { ...change, name: input.name ?? "" } },
    );
    return toRelease(data.updateRelease);
  }
  const data = await gql<{ createRelease: ReleaseData }>(
    `mutation ($input: NewRelease!) { createRelease(input: $input) { ${RELEASE_FIELDS} } }`,
    { input: { ...change, name: input.name, milestoneId: input.milestoneId, repoId: input.repoId } },
  );
  return toRelease(data.createRelease);
}

/** Deletes a draft. */
export async function deleteReleaseDraft(id: string): Promise<void> {
  await gql(`mutation ($id: ID!) { deleteRelease(id: $id) }`, { id });
}

/** The CI of a saved release's fixed commit. */
export async function releaseCi(id: string): Promise<CiLine> {
  const data = await gql<{ release: { ci: { state: string; failedCheck: string | null; problem: string | null } } | null }>(
    `query ($id: ID!) { release(id: $id) { ci { state failedCheck problem } } }`,
    { id },
  );
  if (!data.release) throw new Error("This release no longer exists.");
  const ci = data.release.ci;
  return { state: ci.state.toLowerCase() as CiLine["state"], failedCheck: ci.failedCheck, problem: ci.problem };
}

/**
 * Creates the tag and the release page on GitHub. A refusal is not thrown: the
 * answer is still a draft, with `publishError` saying why.
 */
export async function publishRelease(id: string): Promise<Release> {
  const data = await gql<{ publishRelease: ReleaseData }>(`mutation ($id: ID!) { publishRelease(id: $id) { ${RELEASE_FIELDS} } }`, { id });
  return toRelease(data.publishRelease);
}

/**
 * Whether the GitHub connection lacks Contents write on the repository. Other
 * missing pieces show no chip; publishing refuses with the server's sentence.
 */
export async function contentsWriteMissing(repoId: string): Promise<boolean> {
  const data = await gql<{ releaseAccess: { missing: string | null } }>(
    `query ($repoId: ID!) { releaseAccess(repoId: $repoId) { missing } }`,
    { repoId },
  );
  return data.releaseAccess.missing === "Contents write";
}

import { gql, type Repo } from "./api";

/** Who set one of a repository's recorded values, and when. */
export interface Recording {
  /** `environment`, `setup` or `format`. */
  field: string;
  /** `person`, `run`, or `upgrade` for a value recorded before anyone kept track. */
  setBy: string;
  person: string | null;
  agent: string | null;
  issueKey: string | null;
  runId: string | null;
  setAt: string;
}

/** An environment the server offers a repository. */
export interface EnvironmentChoice {
  name: string;
  label: string;
  /** Whether runs in it read recorded tool folders and get recorded cache variables. */
  recordsTools?: boolean;
}

/** A repository's settings as the dialog edits them. `null`: no environment chosen. */
export interface RepoSettingsDraft {
  environment: string | null;
  setupCommand: string;
  formatCommand: string;
  /** One name per line; absent where the repository's environment records no tools. */
  cacheVariables?: string;
}

/** What `setRepoSettings` sends: only the fields that change. */
export type RepoSettingsChanges = Partial<{
  environment: string;
  setupCommand: string;
  formatCommand: string;
  cacheVariables: string;
}>;

/** The environments the server knows, to choose a repository's from. */
export async function loadEnvironments(): Promise<EnvironmentChoice[]> {
  const data = await gql<{ environments: EnvironmentChoice[] }>(`{ environments { name label recordsTools } }`);
  return data.environments;
}

/** Stores a person's settings; the server keeps them over anything a run finds later. */
export async function saveRepoSettings(id: string, changes: RepoSettingsChanges): Promise<void> {
  await gql(
    `mutation ($id: UUID!, $environment: String, $setupCommand: String, $formatCommand: String, $cacheVariables: String) {
       setRepoSettings(
         id: $id
         environment: $environment
         setupCommand: $setupCommand
         formatCommand: $formatCommand
         cacheVariables: $cacheVariables
       ) { id }
     }`,
    { id, ...changes },
  );
}

function shortDate(iso: string, now: Date): string {
  const date = new Date(iso);
  const sameYear = date.getFullYear() === now.getFullYear();
  return date.toLocaleDateString("en-GB", { day: "numeric", month: "short", year: sameYear ? undefined : "numeric" });
}

/** One line saying who set a value and when, such as "Set by Reza, 4 Dec". */
export function whoSet(recording: Recording, now: Date): string {
  const when = shortDate(recording.setAt, now);
  if (recording.setBy === "person") return `Set by ${recording.person ?? "a person"}, ${when}`;
  if (recording.setBy !== "run") return `Recorded ${when}`;
  const by = recording.agent ? ` by ${recording.agent}` : "";
  const task = recording.issueKey ? ` in ${recording.issueKey}` : "";
  return `Recorded${by}${task}, ${when}`;
}

/** What the dialog edits of a saved repository, as it stores it now. */
export function settingsDraft(repo: Repo): RepoSettingsDraft {
  const { environment, setupCommand, formatCommand, cacheVariables } = repo;
  return { environment, setupCommand, formatCommand, cacheVariables };
}

/** The fields of `draft` that differ from what `before` stores. */
export function changed(before: Repo, draft: RepoSettingsDraft): RepoSettingsChanges {
  const changes: RepoSettingsChanges = {};
  if (draft.environment !== null && draft.environment !== before.environment) changes.environment = draft.environment;
  if (draft.setupCommand !== before.setupCommand) changes.setupCommand = draft.setupCommand;
  if (draft.formatCommand !== before.formatCommand) changes.formatCommand = draft.formatCommand;
  if (draft.cacheVariables !== undefined && draft.cacheVariables !== (before.cacheVariables ?? "")) {
    changes.cacheVariables = draft.cacheVariables;
  }
  return changes;
}

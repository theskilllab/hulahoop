import { gql, type Workspace } from "./api";

/** One time a routine fired, or was due and could not: a row of its run history. */
export interface RoutineFiring {
  id: string;
  /** `schedule`, or `run_now` when a person started it. */
  trigger: string;
  /** `running`, `sent`, `failed` or `skipped`. */
  status: string;
  /** Why it failed or was skipped. */
  reason: string | null;
  startedAt: string;
  /** The report in Lumi's panel, once sent. */
  messageId: string | null;
}

/** Something Lumi does on a schedule and reports in its panel. */
export interface Routine {
  id: string;
  name: string;
  prompt: string;
  /** The schedule in a sentence: "Daily at 18:00". */
  schedule: string;
  /** The workspace's IANA zone the routine keeps time in; UTC when unset. */
  timeZone: string;
  active: boolean;
  nextRunAt: string | null;
  /** The run history, newest first. */
  runs: RoutineFiring[];
}

const FIRING_FIELDS = "id trigger status reason startedAt messageId";

/** A workspace's routines, oldest first, each with its last 20 firings. */
export async function loadRoutines(workspaceId: string): Promise<Routine[]> {
  const data = await gql<{ routines?: Routine[] }>(
    `query ($workspaceId: UUID!) { routines(workspaceId: $workspaceId) {
       id name prompt schedule timeZone active nextRunAt runs(limit: 20) { ${FIRING_FIELDS} }
     } }`,
    { workspaceId },
  );
  return data.routines ?? [];
}

/** Stops a routine running until it is started again. */
export async function stopRoutine(id: string): Promise<void> {
  await gql(`mutation ($id: UUID!) { stopRoutine(id: $id) { id active } }`, { id });
}

/** Starts a stopped routine again. */
export async function startRoutine(id: string): Promise<void> {
  await gql(`mutation ($id: UUID!) { startRoutine(id: $id) { id active } }`, { id });
}

/** Deletes a routine; its past reports stay in Lumi's panel. */
export async function deleteRoutine(id: string): Promise<void> {
  await gql(`mutation ($id: UUID!) { deleteRoutine(id: $id) }`, { id });
}

/** Fires a routine now. A firing that could not start comes back failed, with its reason. */
export async function runRoutineNow(id: string): Promise<Pick<RoutineFiring, "status" | "reason">> {
  const data = await gql<{ runRoutineNow: Pick<RoutineFiring, "status" | "reason"> }>(
    `mutation ($id: UUID!) { runRoutineNow(id: $id) { id status reason } }`,
    { id },
  );
  return data.runRoutineNow;
}

/** Sets the IANA zone the workspace's routines keep time in; owner only. */
export async function setWorkspaceTimeZone(workspaceId: string, timeZone: string): Promise<Pick<Workspace, "id" | "timeZone">> {
  const data = await gql<{ setWorkspaceTimeZone: Pick<Workspace, "id" | "timeZone"> }>(
    `mutation ($workspaceId: UUID!, $timeZone: String!) {
       setWorkspaceTimeZone(workspaceId: $workspaceId, timeZone: $timeZone) { id timeZone }
     }`,
    { workspaceId, timeZone },
  );
  return data.setWorkspaceTimeZone;
}

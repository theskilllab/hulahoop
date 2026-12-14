import { useSyncExternalStore } from "react";
import { invoke, savedRemote } from "./api";
import { localRuns, type LocalRuns } from "./localRuns";
import { hasShell } from "./menu";
import { asNotes, saveNotes } from "./releaseNotes";
import { loadSchema, missingFrom, whenServerLacks, type Needs, type Schema } from "./serverCheck";

/**
 * The app's own updates, as the banner shows them. The shell asks GitHub,
 * downloads, checks the signature and installs; this module decides when to
 * ask, whether the connected server can serve the new version, and whether a
 * local run stands in the way.
 */

/** Why an update was not installed, as the shell's `UpdateFailure.kind` says it. */
export type UpdateFailureReason = "signature" | "download" | "install";

/**
 * What stands between the offer and an install: a run on the app's own
 * server, or that server not answering (which the person may install past).
 */
export type Blocked = "run" | "unreachable" | null;

/** What the banner shows. */
export type UpdateState =
  | { kind: "none" }
  | { kind: "available"; version: string; serverLacks: boolean; blocked: Blocked }
  | { kind: "checking"; version: string }
  | { kind: "installing"; version: string }
  | { kind: "failed"; version: string; reason: UpdateFailureReason };

/**
 * What the last round to ask for a newer app learned, so the mismatch line can
 * say which side is behind: not asked yet, asking, nothing newer, an offer, or
 * the round could not finish.
 */
export type UpdateAnswer = "unasked" | "pending" | "none" | "offered" | "failed";

/** What `update_check` offers: a version, what it needs of the server and its release notes. */
interface Offer {
  version: string;
  needs: unknown;
  notes: unknown;
}

/** How often the app asks for a newer release. */
export const CHECK_EVERY_MS = 4 * 60 * 60 * 1000;
/** How soon it asks again after a round that could not finish. */
export const RETRY_AFTER_MS = 15 * 60 * 1000;
/** How often an offer blocked by a local run asks whether the run has ended. */
export const RUN_POLL_MS = 5000;

const NONE: UpdateState = { kind: "none" };
const FAILURES: readonly string[] = ["signature", "download", "install"];
const ROOTS = ["query", "mutation", "subscription"] as const;

let state: UpdateState = NONE;
let answer: UpdateAnswer = "unasked";
/** Counts rounds; only the newest may publish, as a round it overtook answers for an older moment. */
let rounds = 0;
/** Set while `startUpdateChecks` runs: moves its next round to `RETRY_AFTER_MS` from now. */
let retrySoon: (() => void) | null = null;
/** Set by Dismiss; lasts until the page is loaded again, which is the next launch. */
let dismissed = false;
/** The last version offered, whether the connected server lacks what it needs, and its notes. */
let offered: { version: string; serverLacks: boolean; notes: string | null } | null = null;
const listeners = new Set<() => void>();
/** The pending ask of an offer blocked by a local run. */
let runWatch: ReturnType<typeof setTimeout> | undefined;

function publish(next: UpdateState): void {
  state = next;
  for (const listener of [...listeners]) listener();
}

function settle(next: UpdateAnswer, nextState?: UpdateState): void {
  answer = next;
  publish(nextState ?? state);
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** The banner's state. */
export function useUpdateState(): UpdateState {
  return useSyncExternalStore(subscribe, () => state);
}

/** What the last round to ask for a newer app learned. */
export function useUpdateAnswer(): UpdateAnswer {
  return useSyncExternalStore(subscribe, () => answer);
}

/** The offered release's notes, or null when nothing is offered or it has none. */
export function useOfferedNotes(): string | null {
  return useSyncExternalStore(subscribe, () => offered?.notes ?? null);
}

/** A release with a pre-release part (`0.3.0-rc1`) is never offered: GitHub should not list one, but a mistake must not install it. */
function isPreRelease(version: string): boolean {
  return version.includes("-");
}

function isNeeds(value: unknown): value is Needs {
  if (typeof value !== "object" || value === null) return false;
  const roots = value as Record<string, unknown>;
  return ROOTS.every((root) => typeof roots[root] === "object" && roots[root] !== null);
}

/**
 * Whether the connected server lacks what `needs` lists; null when it cannot
 * be asked. The app's own server is replaced with the app, so it is never
 * compared.
 */
async function serverLacks(needs: unknown, known?: Schema): Promise<boolean | null> {
  if (savedRemote() === null || !isNeeds(needs)) return false;
  const schema = known ?? (await loadSchema());
  if (!schema) return null;
  return missingFrom(needs, schema).missing.length > 0;
}

/**
 * Asks the shell for a newer release and offers it. Resolves to false when the
 * round could not finish (the shell or the server could not be asked), so the
 * caller can try again sooner; the state is then left as it was. `schema`,
 * when given, is the connected server's, so it is not asked again. A round
 * that a newer one overtook publishes nothing and resolves to true.
 */
export async function checkForUpdate(schema?: Schema): Promise<boolean> {
  if (!hasShell() || dismissed || state.kind === "installing" || state.kind === "checking") return true;
  const round = ++rounds;
  try {
    const offer = await invoke<Offer | null>("update_check");
    if (round !== rounds) return true;
    if (!offer || isPreRelease(offer.version)) {
      offered = null;
      settle("none", NONE);
      return true;
    }
    const lacks = await serverLacks(offer.needs, schema);
    if (round !== rounds) return true;
    if (lacks === null) return couldNotFinish();
    if (dismissed) return true;
    const blocked = state.kind === "available" && state.version === offer.version ? state.blocked : null;
    offered = { version: offer.version, serverLacks: lacks, notes: asNotes(offer.notes) };
    settle("offered", { kind: "available", ...offerShown(offered), blocked });
    return true;
  } catch {
    return round !== rounds || couldNotFinish();
  }
}

function couldNotFinish(): false {
  settle("failed");
  return false;
}

/**
 * Asks for a newer app at once when the server check found the server lacks
 * something: the app may be the older side, and then its own update is the
 * fix. An earlier Dismiss is undone, since that fix must not stay hidden.
 */
async function checkOnMismatch(schema: Schema): Promise<void> {
  if (!hasShell() || state.kind === "installing" || state.kind === "checking") return;
  dismissed = false;
  settle("pending");
  if (!(await checkForUpdate(schema))) retrySoon?.();
}

whenServerLacks((schema) => void checkOnMismatch(schema));

/** What the banner's state carries of an offer: its notes travel apart, through `useOfferedNotes`. */
function offerShown(offer: NonNullable<typeof offered>): { version: string; serverLacks: boolean } {
  return { version: offer.version, serverLacks: offer.serverLacks };
}

/** Back to the offer, saying what stands in the way. */
function offerAgain(blocked: Blocked): void {
  if (offered) publish({ kind: "available", ...offerShown(offered), blocked });
}

function blockedByRun(): boolean {
  return state.kind === "available" && state.blocked === "run";
}

/** Asks again after `RUN_POLL_MS`; the offer comes back by itself when the run ends, but nothing installs without a press. */
function watchRun(): void {
  clearTimeout(runWatch);
  runWatch = setTimeout(() => void askWhetherRunEnded(), RUN_POLL_MS);
}

async function askWhetherRunEnded(): Promise<void> {
  if (!blockedByRun()) return;
  const answer = await localRuns();
  if (!blockedByRun()) return;
  if (answer === "active") return watchRun();
  offerAgain(answer === "idle" ? null : "unreachable");
}

/**
 * Whether `answer` stops this press, and if so goes back to the offer saying
 * why. "Install anyway" gets past a server that could not be asked, never past
 * a run that is really active. A press the person dismissed meanwhile stops too.
 */
function stops(answer: LocalRuns, anyway: boolean): boolean {
  if (!offered) return true;
  if (answer === "active") {
    offerAgain("run");
    watchRun();
    return true;
  }
  if (answer === "unreachable" && !anyway) {
    offerAgain("unreachable");
    return true;
  }
  return false;
}

/** A press installs from a failure, or from an offer no run blocks: that one comes back by itself. */
function canInstall(current: UpdateState): boolean {
  if (current.kind === "failed") return true;
  return current.kind === "available" && current.blocked !== "run";
}

function failureKind(error: unknown): string | null {
  const kind = (error as { kind?: unknown } | null)?.kind;
  return typeof kind === "string" ? kind : null;
}

/**
 * Downloads, verifies and installs the offered version, then the shell
 * restarts the app. Nothing is downloaded while a local run is active, and
 * nothing is installed when one started during the download. Every press
 * shows "checking" first, so a press is never without an answer.
 */
export async function installUpdate(): Promise<void> {
  if (!offered || !canInstall(state)) return;
  const anyway = state.kind === "available" && state.blocked === "unreachable";
  const { version, notes } = offered;
  publish({ kind: "checking", version });
  if (stops(await localRuns(), anyway)) return;
  publish({ kind: "installing", version });
  let step: UpdateFailureReason = "download";
  try {
    await invoke("update_download");
    // Saved now, as after the restart the update file may already offer a newer release.
    saveNotes(version, notes);
    if (stops(await localRuns(), anyway)) return;
    step = "install";
    await invoke("update_install");
  } catch (error) {
    const kind = failureKind(error);
    if (kind === "none") {
      offered = null;
      publish(NONE);
      await checkForUpdate();
      return;
    }
    const reason = kind !== null && FAILURES.includes(kind) ? (kind as UpdateFailureReason) : step;
    publish({ kind: "failed", version, reason });
  }
}

/** Hides the offer and stops asking until the next launch. */
export function dismissUpdate(): void {
  dismissed = true;
  offered = null;
  clearTimeout(runWatch);
  publish(NONE);
}

/** Checks now and on a schedule; returns the function that stops the checks. */
export function startUpdateChecks(): () => void {
  let stopped = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const next = (after: number) => {
    clearTimeout(timer);
    timer = setTimeout(() => void round(), after);
  };
  const round = async () => {
    const finished = await checkForUpdate();
    if (stopped) return;
    next(finished ? CHECK_EVERY_MS : RETRY_AFTER_MS);
  };
  retrySoon = () => next(RETRY_AFTER_MS);
  void round();
  return () => {
    stopped = true;
    retrySoon = null;
    clearTimeout(timer);
  };
}

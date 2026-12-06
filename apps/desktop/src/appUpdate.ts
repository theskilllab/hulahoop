import { useSyncExternalStore } from "react";
import { invoke, savedRemote } from "./api";
import { localRunActive } from "./localRuns";
import { hasShell } from "./menu";
import { loadSchema, missingFrom, type Needs } from "./serverCheck";

/**
 * The app's own updates, as the banner shows them. The shell asks GitHub,
 * downloads, checks the signature and installs; this module decides when to
 * ask, whether the connected server can serve the new version, and whether a
 * local run stands in the way.
 */

/** Why an update was not installed, as the shell's `UpdateFailure.kind` says it. */
export type UpdateFailureReason = "signature" | "download" | "install";

/** What the banner shows. */
export type UpdateState =
  | { kind: "none" }
  | { kind: "available"; version: string; serverLacks: boolean; localRun: boolean }
  | { kind: "installing"; version: string }
  | { kind: "failed"; version: string; reason: UpdateFailureReason };

/** What `update_check` offers: a version and what it needs of the server. */
interface Offer {
  version: string;
  needs: unknown;
}

/** How often the app asks for a newer release. */
export const CHECK_EVERY_MS = 4 * 60 * 60 * 1000;
/** How soon it asks again after a round that could not finish. */
export const RETRY_AFTER_MS = 15 * 60 * 1000;

const NONE: UpdateState = { kind: "none" };
const FAILURES: readonly string[] = ["signature", "download", "install"];
const ROOTS = ["query", "mutation", "subscription"] as const;

let state: UpdateState = NONE;
/** Set by Dismiss; lasts until the page is loaded again, which is the next launch. */
let dismissed = false;
/** The last version offered and whether the connected server lacks what it needs. */
let offered: { version: string; serverLacks: boolean } | null = null;
const listeners = new Set<() => void>();

function publish(next: UpdateState): void {
  state = next;
  for (const listener of [...listeners]) listener();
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
async function serverLacks(needs: unknown): Promise<boolean | null> {
  if (savedRemote() === null || !isNeeds(needs)) return false;
  const schema = await loadSchema();
  if (!schema) return null;
  return missingFrom(needs, schema).missing.length > 0;
}

/**
 * Asks the shell for a newer release and offers it. Resolves to false when the
 * round could not finish (the shell or the server could not be asked), so the
 * caller can try again sooner; the state is then left as it was.
 */
export async function checkForUpdate(): Promise<boolean> {
  if (!hasShell() || dismissed || state.kind === "installing") return true;
  try {
    const offer = await invoke<Offer | null>("update_check");
    if (!offer || isPreRelease(offer.version)) {
      offered = null;
      publish(NONE);
      return true;
    }
    const lacks = await serverLacks(offer.needs);
    if (lacks === null) return false;
    if (dismissed) return true;
    offered = { version: offer.version, serverLacks: lacks };
    publish({ kind: "available", ...offered, localRun: false });
    return true;
  } catch {
    return false;
  }
}

/** Back to the offer, saying a local run is active; nothing is installed under it. */
function waitForLocalRun(): void {
  if (offered) publish({ kind: "available", ...offered, localRun: true });
}

function failureKind(error: unknown): string | null {
  const kind = (error as { kind?: unknown } | null)?.kind;
  return typeof kind === "string" ? kind : null;
}

/**
 * Downloads, verifies and installs the offered version, then the shell
 * restarts the app. Nothing is downloaded while a local run is active, and
 * nothing is installed when one started during the download.
 */
export async function installUpdate(): Promise<void> {
  if (!offered || (state.kind !== "available" && state.kind !== "failed")) return;
  const { version } = offered;
  if (await localRunActive()) return waitForLocalRun();
  publish({ kind: "installing", version });
  let step: UpdateFailureReason = "download";
  try {
    await invoke("update_download");
    if (await localRunActive()) return waitForLocalRun();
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
  publish(NONE);
}

/** Checks now and on a schedule; returns the function that stops the checks. */
export function startUpdateChecks(): () => void {
  let stopped = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const round = async () => {
    const finished = await checkForUpdate();
    if (stopped) return;
    timer = setTimeout(() => void round(), finished ? CHECK_EVERY_MS : RETRY_AFTER_MS);
  };
  void round();
  return () => {
    stopped = true;
    clearTimeout(timer);
  };
}

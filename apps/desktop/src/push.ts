/**
 * Push notifications on iPhone and iPad: when the app asks for permission,
 * what it tells the server about the device, and where a tapped notification
 * leads. The notification's text lives in the relay; the app holds none.
 * Every call here catches its own failure, so a missing plugin, an older shell
 * or an older server leaves the app as it was.
 */
import type * as Notifications from "@choochmeque/tauri-plugin-notifications-api";
import { connect, invoke, type IssueSummary } from "./api";
import { loadIssueStatus } from "./issueStatus";

/** The plugin's calls the app uses. */
export type PushPlugin = Pick<typeof Notifications, "isPermissionGranted" | "registerForPushNotifications" | "onNotificationClicked">;

/** A tapped notification, as the plugin hands it over. */
export interface Tap {
  id: number;
  data?: Record<string, string>;
}

/** Where a tap leads: a task, or the Inbox with the item to open (none when the list no longer holds it). */
export type TapTarget = { view: "issue"; id: string } | { view: "inbox"; openId: string | null };

/** The APNs host a device token belongs to. */
export type PushEnvironment = "sandbox" | "production";

/** What `PUT /auth/device` receives. */
export interface RegistrationBody {
  workspace: string;
  platform: "apple";
  token: string;
  environment?: PushEnvironment;
  sound: boolean;
}

/** Set once the app has asked for permission on this device, whatever the answer. */
export const PUSH_ASKED_KEY = "hulahoop.push.asked";

const RUNNING = new Set(["in_progress", "in_review", "blocked"]);

/**
 * What the app does now. It asks the first time a task is running, since that
 * is when a notification can first matter; after a refusal it never asks
 * again, and a grant made later in iOS Settings shows up as `granted`.
 */
export function pushStep(input: { granted: boolean; asked: boolean; running: boolean }): "register" | "ask" | "nothing" {
  if (input.granted) return "register";
  return !input.asked && input.running ? "ask" : "nothing";
}

/** True when a task is in progress, in review or blocked. */
export function hasRunningTask(issues: IssueSummary[]): boolean {
  return issues.some((issue) => RUNNING.has(issue.status));
}

/** The body for the server; an environment other than the two APNs hosts is left out. */
export function registrationBody(input: {
  workspace: string;
  token: string;
  environment: PushEnvironment | null;
  sound: boolean;
}): RegistrationBody {
  const body: RegistrationBody = { workspace: input.workspace, platform: "apple", token: input.token, sound: input.sound };
  if (input.environment === "sandbox" || input.environment === "production") body.environment = input.environment;
  return body;
}

/**
 * Where a tap leads; null for a payload without a string `kind` and `item`.
 * The app's list leaves finished tasks out, so a Done task it does not hold
 * is looked up on the server, and the Inbox is shown only when that does not
 * know it.
 */
export async function tapTarget(
  tap: Tap,
  issues: IssueSummary[],
  taskExists: (id: string) => Promise<boolean> = taskOnServer,
): Promise<TapTarget | null> {
  const kind = tap.data?.kind;
  const item = tap.data?.item;
  if (typeof kind !== "string" || typeof item !== "string") return null;
  if (kind !== "done") return { view: "inbox", openId: item };
  const known = issues.some((issue) => issue.id === item) || (await taskExists(item));
  return known ? { view: "issue", id: item } : { view: "inbox", openId: null };
}

/** True when the server still has the task; false when it is gone or cannot be asked. */
async function taskOnServer(id: string): Promise<boolean> {
  try {
    return (await loadIssueStatus(id)) !== null;
  } catch {
    return false;
  }
}

let plugin: Promise<PushPlugin | null> | null = null;

/** The plugin's package, imported once; null when it cannot be loaded. */
export function loadPushPlugin(): Promise<PushPlugin | null> {
  // One import shared by every caller: two imports racing for the same module are not safe in every loader.
  plugin ??= import("@choochmeque/tauri-plugin-notifications-api").catch(() => null);
  return plugin;
}

/**
 * The device token for `step`, or null when there is none to send. Asking is
 * kept as done even when the call fails. The plugin answers with a token even
 * after a refusal, so the permission is read again afterwards.
 */
export async function deviceToken(push: PushPlugin, step: "register" | "ask"): Promise<string | null> {
  try {
    if (step === "register") return await push.registerForPushNotifications();
    let token: string;
    try {
      token = await push.registerForPushNotifications();
    } finally {
      localStorage.setItem(PUSH_ASKED_KEY, "yes");
    }
    return (await push.isPermissionGranted()) ? token : null;
  } catch {
    return null;
  }
}

/** Whether permission is granted; false when the plugin cannot say. */
export async function permissionGranted(push: PushPlugin): Promise<boolean> {
  try {
    return await push.isPermissionGranted();
  } catch {
    return false;
  }
}

/** The APNs host the shell was built for; null from a shell that does not say. */
export async function pushEnvironment(): Promise<PushEnvironment | null> {
  try {
    const answer = await invoke<string>("push_environment");
    return answer === "sandbox" || answer === "production" ? answer : null;
  } catch {
    return null;
  }
}

/** Tells the server about the device; true only when it accepted. A 404 from an older server is false too. */
export async function registerDevice(body: RegistrationBody): Promise<boolean> {
  try {
    const { url, token } = await connect();
    const response = await fetch(`${url}/auth/device`, {
      method: "PUT",
      headers: { authorization: `Bearer ${token}`, "content-type": "application/json" },
      body: JSON.stringify(body),
    });
    return response.ok;
  } catch {
    return false;
  }
}

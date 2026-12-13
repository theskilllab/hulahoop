/**
 * Which of Lumi's reports this person has not seen on this device.
 *
 * Unread is one person's on one device, so it lives in `localStorage`, per
 * workspace, as the `createdAt` of the newest message seen. Only a routine's
 * report counts: an answer arrives while the person is waiting for it.
 */
import type { LumiMessage } from "./api";

/** Stored when a workspace has no message yet: everything later is news. */
export const NOTHING_SEEN = "1970-01-01T00:00:00Z";

const key = (workspaceId: string) => `hulahoop.lumi.seen.${workspaceId}`;

/** The stored `createdAt` of the newest message seen in a workspace; null before the first load. */
export function readSeen(workspaceId: string): string | null {
  return localStorage.getItem(key(workspaceId));
}

/** Stores the `createdAt` of the newest message seen in a workspace. */
export function writeSeen(workspaceId: string, at: string): void {
  localStorage.setItem(key(workspaceId), at);
}

// The server writes a varying number of fraction digits, so string order is not time order.
const later = (a: string, b: string) => Date.parse(a) > Date.parse(b);

/** The newest message's createdAt, by time; null for an empty list. */
export function newestAt(messages: LumiMessage[]): string | null {
  let newest: string | null = null;
  for (const message of messages) {
    if (newest === null || later(message.createdAt, newest)) newest = message.createdAt;
  }
  return newest;
}

/** Reports (routineId set) created after seenAt, oldest first. */
export function unreadReports(messages: LumiMessage[], seenAt: string): LumiMessage[] {
  return messages
    .filter((message) => message.routineId && later(message.createdAt, seenAt))
    .sort((a, b) => Date.parse(a.createdAt) - Date.parse(b.createdAt));
}

/**
 * What is seen after a load. With the panel open everything shown is seen;
 * closed, the stored value stays. With nothing stored, what is already there
 * counts as seen, so the first run after the update shows no badge.
 */
export function seenAfter(stored: string | null, messages: LumiMessage[], open: boolean): string {
  const newest = newestAt(messages);
  if (stored === null) return newest ?? NOTHING_SEEN;
  if (open && newest !== null && later(newest, stored)) return newest;
  return stored;
}

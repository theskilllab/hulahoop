/**
 * The Inbox count on the app's icon: the Dock badge on macOS, the icon's badge
 * on iPhone and iPad. The page owns the number; the shell
 * (src-tauri/src/dock/, in both shells) only draws it. Zero clears it.
 */
import { useEffect } from "react";
import { invoke } from "./api";
import { shellKind } from "./shell";

let lastSent: number | null = null;

/** Forgets the last count sent, so the next one is sent whatever it is. For tests. */
export function forgetSentBadge(): void {
  lastSent = null;
}

/** Hands the shell the count unless it equals the last one sent. Without a shell it does nothing. */
export function syncDockBadge(count: number): void {
  if (shellKind() === "none" || count === lastSent) return;
  lastSent = count;
  // An older shell without the command must not break the page; the next sync tries again.
  invoke("set_dock_badge", { count }).catch(() => {
    if (lastSent === count) lastSent = null;
  });
}

/** Keeps the app's icon showing `count`. */
export function useDockBadge(count: number): void {
  useEffect(() => syncDockBadge(count), [count]);
}

/**
 * What the page runs in: a browser tab with no shell, the desktop shell, or the
 * mobile shell, which signs in to a server and has none of the desktop's
 * commands. It imports nothing from the app, so `api.ts` and `menu.ts` can both
 * read it.
 */

export type ShellKind = "none" | "desktop" | "mobile";

interface ShellBridge {
  invoke: (command: string, args?: unknown) => Promise<unknown>;
}

/** What `shell_info` said; a shell that has not been asked is a desktop shell. */
let learned: Exclude<ShellKind, "none"> = "desktop";

function bridge(): ShellBridge | undefined {
  return (window as unknown as { __TAURI_INTERNALS__?: ShellBridge }).__TAURI_INTERNALS__;
}

/** Asks the shell once. Never rejects. A shell that does not know `shell_info` is a desktop shell. */
export async function loadShell(): Promise<void> {
  const shell = bridge();
  if (!shell) return;
  try {
    const info = (await shell.invoke("shell_info")) as { kind?: unknown } | null;
    learned = info?.kind === "mobile" ? "mobile" : "desktop";
  } catch {
    // Shells built before `shell_info` existed are all desktop shells.
    learned = "desktop";
  }
}

/** "none" without a bridge; otherwise what loadShell learned, "desktop" until it has. */
export function shellKind(): ShellKind {
  // Read every time: tests add and remove the bridge without loading again.
  return bridge() ? learned : "none";
}

/** True under the desktop shell, the only one with a menu, tray, updater and local server. */
export const hasDesktopShell = () => shellKind() === "desktop";

/** True under the mobile shell, which only signs in to a server. */
export const isMobileShell = () => shellKind() === "mobile";

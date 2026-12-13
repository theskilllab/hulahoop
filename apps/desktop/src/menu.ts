/**
 * The macOS menu bar's commands, as the page sees them.
 *
 * The native menu (src-tauri/src/menu.rs) sends a click or its key equivalent
 * as a `hulahoop:menu` window event carrying one of these ids. In a browser tab
 * there is no menu, so the key handler maps the same shortcuts to the same ids
 * with `commandForKey`; either way App runs them through one function.
 */
import { hasDesktopShell } from "./shell";
import { savedPalette, THEMES } from "./theme";

/** `settings`, `new.<thing>`, `view.<toggle>`, `go.<view>` or `theme:<theme id>`. */
export type MenuCommand = string;

/** The Go menu's ⌘1…⌘9 destinations, in order. */
export const GO_VIEWS = ["inbox", "tasks", "projects", "milestones", "artifacts", "agents", "cost", "prs", "activity"] as const;

/** Letter and punctuation shortcuts with ⌘ alone. */
const PLAIN_SHORTCUTS: Record<string, MenuCommand> = {
  ",": "settings",
  k: "view.search",
  n: "new.task",
  j: "view.lumi",
};

interface ShellBridge {
  invoke: (command: string, args?: unknown) => Promise<unknown>;
}

function bridge(): ShellBridge | undefined {
  return (window as unknown as { __TAURI_INTERNALS__?: ShellBridge }).__TAURI_INTERNALS__;
}

/** True under the desktop shell, where the native menu owns the shortcuts. */
export function hasShell(): boolean {
  return hasDesktopShell();
}

/** The menu command a key press stands for, or null when the menu does not own it. */
export function commandForKey(event: KeyboardEvent): MenuCommand | null {
  if (!(event.metaKey || event.ctrlKey) || event.shiftKey) return null;
  const key = event.key.toLowerCase();
  if (event.altKey) return key === "s" ? "view.sidebar" : null;
  if (key in PLAIN_SHORTCUTS) return PLAIN_SHORTCUTS[key];
  const digit = Number(key);
  if (key.length === 1 && digit >= 1 && digit <= 9) return `go.${GO_VIEWS[digit - 1]}`;
  return null;
}

/** The Theme submenu's items: every theme, in order, named as the menu shows it. */
export function themeMenuEntries(): { id: string; label: string; group: string }[] {
  return THEMES.map((theme) => ({
    id: theme.id,
    group: theme.group,
    label: theme.kind === "auto" ? "Match System" : theme.name === theme.group ? theme.name : `${theme.group} ${theme.name}`,
  }));
}

/** Tells the shell which themes to list and which one to check. Without a shell it does nothing. */
export function syncThemeMenu(): void {
  const shell = bridge();
  if (!shell || !hasShell()) return;
  const args = { themes: themeMenuEntries(), current: savedPalette() };
  // An older shell without the command must not break the page.
  Promise.resolve()
    .then(() => shell.invoke("set_theme_menu", args))
    .catch(() => undefined);
}

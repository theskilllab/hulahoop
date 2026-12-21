/**
 * The mobile shell's bridge for the measuring check, which runs in a browser
 * and cannot import `vi`: the same answers as `src/test/mobileShell.ts`.
 */

/**
 * Answers `shell_info` with the mobile shell and refuses every other command,
 * as Tauri does for one it does not register. The real shell also has
 * `set_dock_badge` and `push_environment`; the page ignores their refusal.
 */
export function installMeasureShell(): void {
  const invoke = (command: string) => {
    if (command === "shell_info") return Promise.resolve({ kind: "mobile" });
    return Promise.reject(new Error(`Command ${command} not found`));
  };
  (window as unknown as { __TAURI_INTERNALS__: { invoke: typeof invoke } }).__TAURI_INTERNALS__ = { invoke };
}

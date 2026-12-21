import { vi } from "vitest";

type Bridge = { invoke: ReturnType<typeof vi.fn> };
const shellWindow = window as unknown as { __TAURI_INTERNALS__?: Bridge };

/**
 * Installs the mobile shell's bridge: it answers `shell_info` with
 * `{ kind: "mobile" }` and refuses every other command, as Tauri does for a
 * command the shell does not register. The real shell also has
 * `set_dock_badge` and `push_environment`; the page ignores their refusal.
 * Call `loadShell()` after it.
 */
export function installMobileShell(): Bridge {
  const bridge: Bridge = {
    invoke: vi.fn((command: string) => {
      if (command === "shell_info") return Promise.resolve({ kind: "mobile" });
      return Promise.reject(new Error(`Command ${command} not found`));
    }),
  };
  shellWindow.__TAURI_INTERNALS__ = bridge;
  return bridge;
}

/** Takes the bridge away again, so the next test starts in a browser. */
export function removeShell() {
  delete shellWindow.__TAURI_INTERNALS__;
}

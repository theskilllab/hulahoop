/**
 * What the page runs in, as the shell tells it once at start: no shell (a
 * browser tab), the desktop shell, or the mobile shell, which has none of the
 * desktop's commands.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

type Bridge = { invoke: ReturnType<typeof vi.fn> };
const shellWindow = window as unknown as { __TAURI_INTERNALS__?: Bridge };

/** A fresh copy of the module, so what one test learned does not leak into the next. */
async function freshShell() {
  vi.resetModules();
  return import("./shell");
}

function withBridge(answer: (command: string) => Promise<unknown>): Bridge {
  const bridge: Bridge = { invoke: vi.fn((command: string) => answer(command)) };
  shellWindow.__TAURI_INTERNALS__ = bridge;
  return bridge;
}

beforeEach(() => {
  delete shellWindow.__TAURI_INTERNALS__;
});
afterEach(() => {
  delete shellWindow.__TAURI_INTERNALS__;
});

describe("shellKind", () => {
  it("is none without a bridge, even after loading", async () => {
    const shell = await freshShell();
    await shell.loadShell();
    expect(shell.shellKind()).toBe("none");
    expect(shell.hasDesktopShell()).toBe(false);
    expect(shell.isMobileShell()).toBe(false);
  });

  it("is mobile when shell_info answers mobile", async () => {
    const bridge = withBridge((command) =>
      command === "shell_info" ? Promise.resolve({ kind: "mobile" }) : Promise.reject(new Error(`Command ${command} not found`)),
    );
    const shell = await freshShell();
    await shell.loadShell();
    expect(bridge.invoke.mock.calls.map(([command]) => command)).toContain("shell_info");
    expect(shell.shellKind()).toBe("mobile");
    expect(shell.isMobileShell()).toBe(true);
    expect(shell.hasDesktopShell()).toBe(false);
  });

  it("is desktop when shell_info answers desktop", async () => {
    withBridge(() => Promise.resolve({ kind: "desktop" }));
    const shell = await freshShell();
    await shell.loadShell();
    expect(shell.shellKind()).toBe("desktop");
    expect(shell.hasDesktopShell()).toBe(true);
  });

  it("is desktop when the shell does not know shell_info, and loading does not reject", async () => {
    withBridge((command) => Promise.reject(new Error(`Command ${command} not found`)));
    const shell = await freshShell();
    await expect(shell.loadShell()).resolves.toBeUndefined();
    expect(shell.shellKind()).toBe("desktop");
    expect(shell.hasDesktopShell()).toBe(true);
  });

  it("is desktop under a bridge before loadShell has run", async () => {
    const bridge = withBridge(() => Promise.resolve({ kind: "mobile" }));
    const shell = await freshShell();
    expect(shell.shellKind()).toBe("desktop");
    expect(bridge.invoke).not.toHaveBeenCalled();
  });

  it("reads the bridge on every call, so removing it is none again", async () => {
    withBridge(() => Promise.resolve({ kind: "mobile" }));
    const shell = await freshShell();
    await shell.loadShell();
    expect(shell.shellKind()).toBe("mobile");
    delete shellWindow.__TAURI_INTERNALS__;
    expect(shell.shellKind()).toBe("none");
  });
});

describe("hasShell in menu.ts", () => {
  it("is false under the mobile shell", async () => {
    withBridge((command) => (command === "shell_info" ? Promise.resolve({ kind: "mobile" }) : Promise.reject(new Error("no"))));
    const shell = await freshShell();
    const menu = await import("./menu");
    await shell.loadShell();
    expect(menu.hasShell()).toBe(false);
  });

  it("is true under the desktop shell", async () => {
    withBridge(() => Promise.resolve({ kind: "desktop" }));
    const shell = await freshShell();
    const menu = await import("./menu");
    await shell.loadShell();
    expect(menu.hasShell()).toBe(true);
  });

  it("syncThemeMenu sends nothing under the mobile shell", async () => {
    const bridge = withBridge((command) =>
      command === "shell_info" ? Promise.resolve({ kind: "mobile" }) : Promise.reject(new Error("no")),
    );
    const shell = await freshShell();
    const menu = await import("./menu");
    await shell.loadShell();
    bridge.invoke.mockClear();
    menu.syncThemeMenu();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(bridge.invoke).not.toHaveBeenCalled();
  });
});

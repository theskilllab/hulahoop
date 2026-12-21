import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { forgetSentBadge, syncDockBadge } from "./dockBadge";
import { loadShell } from "./shell";

type Bridge = { invoke: ReturnType<typeof vi.fn> };
const shellWindow = window as unknown as { __TAURI_INTERNALS__?: Bridge };
const flush = () => new Promise((resolve) => setTimeout(resolve, 0));
const sent = (bridge: Bridge) =>
  bridge.invoke.mock.calls.filter(([command]) => command === "set_dock_badge").map(([command, args]) => [command, args]);

function withShell(invoke = vi.fn().mockResolvedValue(null)): Bridge {
  const bridge: Bridge = { invoke };
  shellWindow.__TAURI_INTERNALS__ = bridge;
  return bridge;
}

beforeEach(() => {
  forgetSentBadge();
  delete shellWindow.__TAURI_INTERNALS__;
});
afterEach(() => {
  delete shellWindow.__TAURI_INTERNALS__;
});

describe("syncDockBadge", () => {
  it("does nothing without a shell", async () => {
    expect(() => syncDockBadge(3)).not.toThrow();
    await flush();
  });

  it("sends the first count", async () => {
    const bridge = withShell();
    syncDockBadge(3);
    await flush();
    expect(sent(bridge)).toEqual([["set_dock_badge", { count: 3 }]]);
  });

  it("does not send the same count twice, and sends a change", async () => {
    const bridge = withShell();
    syncDockBadge(3);
    await flush();
    syncDockBadge(3);
    await flush();
    syncDockBadge(5);
    await flush();
    expect(sent(bridge)).toEqual([
      ["set_dock_badge", { count: 3 }],
      ["set_dock_badge", { count: 5 }],
    ]);
  });

  it("sends zero, which clears the icon", async () => {
    const bridge = withShell();
    syncDockBadge(2);
    await flush();
    syncDockBadge(0);
    await flush();
    expect(sent(bridge).at(-1)).toEqual(["set_dock_badge", { count: 0 }]);
  });

  it("sends the true number, not 99+", async () => {
    const bridge = withShell();
    syncDockBadge(250);
    await flush();
    expect(sent(bridge)).toEqual([["set_dock_badge", { count: 250 }]]);
  });

  it("swallows a refusal and sends the same count again next time", async () => {
    const bridge = withShell(vi.fn().mockRejectedValueOnce(new Error("unknown command")).mockResolvedValue(null));
    syncDockBadge(3);
    await flush();
    syncDockBadge(3);
    await flush();
    expect(sent(bridge)).toHaveLength(2);
  });
});

describe("syncDockBadge under the mobile shell", () => {
  afterEach(async () => {
    // A shell that does not know `shell_info` is a desktop one: the next test starts there again.
    withShell(vi.fn().mockRejectedValue(new Error("unknown command")));
    await loadShell();
    delete shellWindow.__TAURI_INTERNALS__;
  });

  it("hands the iPhone or iPad the count for its icon", async () => {
    const bridge = withShell(
      vi.fn((command: string) => Promise.resolve(command === "shell_info" ? { kind: "mobile" } : null)),
    );
    await loadShell();
    syncDockBadge(4);
    await flush();
    expect(sent(bridge)).toEqual([["set_dock_badge", { count: 4 }]]);
  });
});

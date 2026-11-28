import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("./api", () => ({
  connect: vi.fn(async () => ({ url: "http://127.0.0.1:7777", token: "secret" })),
}));

import {
  announce,
  concerns,
  FALLBACK_POLL_MS,
  onWorkspaceChange,
  touches,
  useReloadOnChange,
  watchWorkspace,
  type WorkspaceChange,
} from "./changes";

/** Just enough of a WebSocket to answer the client and to drop on it. */
class FakeSocket {
  static CONNECTING = 0;
  static OPEN = 1;
  static CLOSING = 2;
  static CLOSED = 3;
  static all: FakeSocket[] = [];

  readyState = FakeSocket.CONNECTING;
  sent: Record<string, unknown>[] = [];
  onopen: (() => void) | null = null;
  onmessage: ((event: { data: string }) => void) | null = null;
  onclose: ((event: { code: number; reason: string }) => void) | null = null;

  constructor(readonly url: string) {
    FakeSocket.all.push(this);
  }

  send(text: string) {
    this.sent.push(JSON.parse(text) as Record<string, unknown>);
  }

  close() {
    this.readyState = FakeSocket.CLOSED;
  }

  /** The server accepts the connection and the subscription starts. */
  accept() {
    this.readyState = FakeSocket.OPEN;
    this.onopen?.();
    this.onmessage?.({ data: JSON.stringify({ type: "connection_ack" }) });
  }

  push(change: Partial<WorkspaceChange>) {
    const id = this.sent.find((message) => message.type === "subscribe")?.id;
    const workspaceChanges = { tables: [], issueIds: [], runIds: [], reloadAll: false, ...change };
    this.onmessage?.({ data: JSON.stringify({ type: "next", id, payload: { data: { workspaceChanges } } }) });
  }

  drop() {
    this.readyState = FakeSocket.CLOSED;
    this.onclose?.({ code: 1006, reason: "" });
  }
}

const change = (over: Partial<WorkspaceChange> = {}): WorkspaceChange => ({
  tables: [],
  issueIds: [],
  runIds: [],
  reloadAll: false,
  ...over,
});

/** Lets the promise behind `subscribe` settle, so the socket exists. */
const settle = () => act(async () => void (await vi.advanceTimersByTimeAsync(0)));

beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal("WebSocket", FakeSocket);
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  FakeSocket.all = [];
});

describe("which changes a screen cares about", () => {
  it("matches a change by its tables", () => {
    expect(touches(change({ tables: ["comments", "issues"] }), ["issues"])).toBe(true);
    expect(touches(change({ tables: ["run_events"] }), ["issues", "comments"])).toBe(false);
  });

  it("takes a change that names no ids as possibly its own", () => {
    expect(concerns(["a", "b"], "a")).toBe(true);
    expect(concerns(["b"], "a")).toBe(false);
    expect(concerns([], "a")).toBe(true);
  });
});

describe("useReloadOnChange", () => {
  it("reloads for a change it shows and not for an unrelated table", async () => {
    const reload = vi.fn(async () => {});
    renderHook(() => useReloadOnChange(reload, (seen) => touches(seen, ["issues"])));
    expect(reload).not.toHaveBeenCalled();

    await act(async () => announce(change({ tables: ["run_events"] })));
    expect(reload).not.toHaveBeenCalled();

    await act(async () => announce(change({ tables: ["issues"] })));
    expect(reload).toHaveBeenCalledTimes(1);
  });

  it("runs exactly one more reload for changes that arrive during one", async () => {
    let finish: (() => void) | null = null;
    const reload = vi.fn(() => new Promise<void>((resolve) => (finish = resolve)));
    renderHook(() => useReloadOnChange(reload, () => true));

    await act(async () => announce(change({ tables: ["issues"] })));
    expect(reload).toHaveBeenCalledTimes(1);
    // Three more land while the first reload is still out.
    await act(async () => {
      announce(change({ tables: ["issues"] }));
      announce(change({ tables: ["comments"] }));
      announce(change({ tables: ["runs"] }));
    });
    expect(reload).toHaveBeenCalledTimes(1);

    await act(async () => finish?.());
    expect(reload).toHaveBeenCalledTimes(2);
    await act(async () => finish?.());
    expect(reload).toHaveBeenCalledTimes(2);
  });

  it("reloads when events were missed, whatever the screen shows", async () => {
    const reload = vi.fn(async () => {});
    renderHook(() => useReloadOnChange(reload, () => false));
    await act(async () => announce(change({ reloadAll: true })));
    expect(reload).toHaveBeenCalledTimes(1);
  });

  it("falls back to a slow poll, and stops with the screen", async () => {
    const reload = vi.fn(async () => {});
    const { unmount } = renderHook(() => useReloadOnChange(reload, () => false));
    await act(async () => void (await vi.advanceTimersByTimeAsync(FALLBACK_POLL_MS - 1)));
    expect(reload).not.toHaveBeenCalled();
    await act(async () => void (await vi.advanceTimersByTimeAsync(1)));
    expect(reload).toHaveBeenCalledTimes(1);

    unmount();
    await act(async () => {
      announce(change({ reloadAll: true }));
      await vi.advanceTimersByTimeAsync(FALLBACK_POLL_MS * 2);
    });
    expect(reload).toHaveBeenCalledTimes(1);
  });

  it("does nothing while disabled", async () => {
    const reload = vi.fn(async () => {});
    renderHook(() => useReloadOnChange(reload, () => true, false));
    await act(async () => {
      announce(change({ reloadAll: true }));
      await vi.advanceTimersByTimeAsync(FALLBACK_POLL_MS);
    });
    expect(reload).not.toHaveBeenCalled();
  });
});

describe("watchWorkspace", () => {
  it("subscribes for the workspace and hands every event to the screens", async () => {
    const seen: WorkspaceChange[] = [];
    const stopListening = onWorkspaceChange((event) => seen.push(event));
    const stop = watchWorkspace("w1");
    await settle();
    const socket = FakeSocket.all[0];
    socket.accept();
    const subscribe = socket.sent.find((message) => message.type === "subscribe") as {
      payload: { query: string; variables: unknown };
    };
    expect(subscribe.payload.query).toContain("workspaceChanges");
    expect(subscribe.payload.variables).toEqual({ workspaceId: "w1" });
    // The first connection follows the screens' own first load: no reload is asked for.
    expect(seen).toEqual([]);

    socket.push({ tables: ["comments"], issueIds: ["i1"] });
    expect(seen).toEqual([change({ tables: ["comments"], issueIds: ["i1"] })]);
    stop();
    stopListening();
  });

  it("asks for one full reload after it reconnects", async () => {
    const seen: WorkspaceChange[] = [];
    const stopListening = onWorkspaceChange((event) => seen.push(event));
    const stop = watchWorkspace("w1");
    await settle();
    FakeSocket.all[0].accept();
    FakeSocket.all[0].drop();
    expect(seen).toEqual([]);

    // It comes back after the first backoff step.
    await act(async () => void (await vi.advanceTimersByTimeAsync(1_000)));
    expect(FakeSocket.all).toHaveLength(2);
    FakeSocket.all[1].accept();
    expect(seen).toEqual([change({ reloadAll: true })]);
    stop();
    stopListening();
  });

  it("opens nothing without a workspace, and nothing more once stopped", async () => {
    watchWorkspace(null)();
    await settle();
    expect(FakeSocket.all).toHaveLength(0);

    const stop = watchWorkspace("w1");
    await settle();
    FakeSocket.all[0].accept();
    stop();
    FakeSocket.all[0].drop();
    await act(async () => void (await vi.advanceTimersByTimeAsync(30_000)));
    expect(FakeSocket.all).toHaveLength(1);
  });
});

import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("./api", () => ({
  connect: vi.fn(async () => ({
    url: "http://127.0.0.1:7777",
    token: "secret",
  })),
}));

import {
  announce,
  BANNER_AFTER_MS,
  concerns,
  FALLBACK_POLL_MS,
  onWorkspaceChange,
  touches,
  useReloadOnChange,
  watchWorkspace,
  type WorkspaceChange,
  QUIET_AFTER_MS,
  SUSPECT_AFTER_MS,
} from "./changes";
import { retryNow, useConnection } from "./connection";
import { clearOutdated, reportOutdated, useOutdated } from "./serverAge";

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
    const workspaceChanges = {
      tables: [],
      issueIds: [],
      runIds: [],
      reloadAll: false,
      ...change,
    };
    this.onmessage?.({
      data: JSON.stringify({
        type: "next",
        id,
        payload: { data: { workspaceChanges } },
      }),
    });
  }

  drop(code = 1006) {
    this.readyState = FakeSocket.CLOSED;
    this.onclose?.({ code, reason: "" });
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
const settle = () =>
  act(async () => void (await vi.advanceTimersByTimeAsync(0)));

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
    expect(
      touches(change({ tables: ["comments", "issues"] }), ["issues"]),
    ).toBe(true);
    expect(
      touches(change({ tables: ["run_events"] }), ["issues", "comments"]),
    ).toBe(false);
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
    renderHook(() =>
      useReloadOnChange(reload, (seen) => touches(seen, ["issues"])),
    );
    expect(reload).not.toHaveBeenCalled();

    await act(async () => announce(change({ tables: ["run_events"] })));
    expect(reload).not.toHaveBeenCalled();

    await act(async () => announce(change({ tables: ["issues"] })));
    expect(reload).toHaveBeenCalledTimes(1);
  });

  it("runs exactly one more reload for changes that arrive during one", async () => {
    let finish: (() => void) | null = null;
    const reload = vi.fn(
      () => new Promise<void>((resolve) => (finish = resolve)),
    );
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
    const { unmount } = renderHook(() =>
      useReloadOnChange(reload, () => false),
    );
    await act(
      async () =>
        void (await vi.advanceTimersByTimeAsync(FALLBACK_POLL_MS - 1)),
    );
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
    const subscribe = socket.sent.find(
      (message) => message.type === "subscribe",
    ) as {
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

describe("a connection that dies without closing", () => {
  const advance = (ms: number) =>
    act(async () => void (await vi.advanceTimersByTimeAsync(ms)));

  async function watching() {
    const seen: WorkspaceChange[] = [];
    const stopListening = onWorkspaceChange((event) => seen.push(event));
    const stop = watchWorkspace("w1");
    await settle();
    FakeSocket.all[0].accept();
    return {
      seen,
      stop: () => {
        stop();
        stopListening();
      },
    };
  }

  it("takes the server's empty change as a sign of life and reloads nothing for it", async () => {
    const { seen, stop } = await watching();
    for (let beat = 0; beat < 4; beat += 1) {
      await advance(30_000);
      FakeSocket.all[0].push({});
    }
    expect(seen).toEqual([]);
    expect(FakeSocket.all).toHaveLength(1);
    stop();
  });

  it("reconnects after too long a silence, and asks for a full reload", async () => {
    const { seen, stop } = await watching();
    await advance(QUIET_AFTER_MS - 1);
    expect(FakeSocket.all).toHaveLength(1);
    await advance(1);
    expect(FakeSocket.all[0].readyState).toBe(FakeSocket.CLOSED);

    await advance(1_000);
    expect(FakeSocket.all).toHaveLength(2);
    FakeSocket.all[1].accept();
    expect(seen).toEqual([change({ reloadAll: true })]);
    stop();
  });

  it("checks at once when the window comes back to a connection that missed a beat", async () => {
    const { stop } = await watching();
    await advance(SUSPECT_AFTER_MS - 1);
    document.dispatchEvent(new Event("visibilitychange"));
    await settle();
    expect(FakeSocket.all).toHaveLength(1);

    await advance(2);
    window.dispatchEvent(new Event("online"));
    await settle();
    expect(FakeSocket.all).toHaveLength(2);
    expect(FakeSocket.all[0].readyState).toBe(FakeSocket.CLOSED);
    stop();
  });

  it("ignores a connection it replaced", async () => {
    const { seen, stop } = await watching();
    await advance(SUSPECT_AFTER_MS + 1);
    window.dispatchEvent(new Event("online"));
    await settle();
    FakeSocket.all[1].accept();
    seen.length = 0;
    FakeSocket.all[0].push({ tables: ["issues"] });
    expect(seen).toEqual([]);
    stop();
  });
});

describe("what the banner is told", () => {
  const advance = (ms: number) =>
    act(async () => void (await vi.advanceTimersByTimeAsync(ms)));
  const newest = () => FakeSocket.all[FakeSocket.all.length - 1];

  async function watching() {
    const { result } = renderHook(() => useConnection());
    const stop = watchWorkspace("w1");
    await settle();
    FakeSocket.all[0].accept();
    return { state: () => result.current, stop };
  }

  it("says nothing about a drop that heals within five seconds", async () => {
    const { state, stop } = await watching();
    FakeSocket.all[0].drop();
    await advance(1_000);
    act(() => newest().accept());
    await advance(BANNER_AFTER_MS);
    expect(state()).toBe("ok");
    stop();
  });

  it("says the connection is down after five seconds, and that it is back", async () => {
    const { state, stop } = await watching();
    FakeSocket.all[0].drop();
    await advance(BANNER_AFTER_MS - 1);
    expect(state()).toBe("ok");
    await advance(1);
    expect(state()).toBe("down");

    act(() => newest().accept());
    expect(state()).toBe("ok");
    stop();
  });

  it("retries at once when asked, instead of waiting out the backoff", async () => {
    const { stop } = await watching();
    FakeSocket.all[0].drop();
    await advance(1_000);
    newest().drop();
    // The second wait is two seconds; asking skips it.
    const before = FakeSocket.all.length;
    act(() => retryNow());
    await settle();
    expect(FakeSocket.all).toHaveLength(before + 1);
    stop();
  });

  it("says the server refused, and does not try again", async () => {
    const { state, stop } = await watching();
    act(() => FakeSocket.all[0].drop(4403));
    expect(state()).toBe("refused");
    await advance(60_000);
    expect(FakeSocket.all).toHaveLength(1);
    stop();
  });

  it("is quiet again once the workspace is no longer watched", async () => {
    const { state, stop } = await watching();
    FakeSocket.all[0].drop();
    await advance(BANNER_AFTER_MS);
    expect(state()).toBe("down");
    act(() => stop());
    expect(state()).toBe("ok");
  });
});

describe("the outdated flag across a reconnect", () => {
  afterEach(() => {
    act(() => clearOutdated());
  });

  it("stays up when the first connection is accepted", async () => {
    const flag = renderHook(() => useOutdated());
    act(() => reportOutdated());
    const stop = watchWorkspace("w1");
    await settle();
    act(() => FakeSocket.all[0].accept());
    expect(flag.result.current).toBe(true);
    stop();
  });

  async function reconnect() {
    const stop = watchWorkspace("w1");
    await settle();
    act(() => FakeSocket.all[0].accept());
    act(() => FakeSocket.all[0].drop());
    await act(async () => void (await vi.advanceTimersByTimeAsync(1_000)));
    expect(FakeSocket.all).toHaveLength(2);
    act(() => FakeSocket.all[1].accept());
    return stop;
  }

  it("comes down when the connection comes back", async () => {
    const flag = renderHook(() => useOutdated());
    act(() => reportOutdated());
    const stop = await reconnect();
    expect(flag.result.current).toBe(false);
    stop();
  });

  it("comes down before the screens reload, so a still-old server raises it again", async () => {
    const flag = renderHook(() => useOutdated());
    act(() => reportOutdated());
    // A screen reloading against a server that is still old is rejected again.
    const stopListening = onWorkspaceChange((event) => {
      if (event.reloadAll) reportOutdated();
    });
    const stop = await reconnect();
    expect(flag.result.current).toBe(true);
    stop();
    stopListening();
  });
});

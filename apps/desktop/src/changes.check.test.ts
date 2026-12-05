/**
 * A reconnect may mean the server was restarted on another version, so the app
 * checks it again; the first connection follows the check made on connect.
 */
import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("./api", () => ({
  connect: vi.fn(async () => ({ url: "http://127.0.0.1:7777", token: "secret" })),
}));
const check = vi.hoisted(() => ({ checkServer: vi.fn() }));
vi.mock("./serverCheck", () => check);
// The order of calls is read from the store's own door: a hook's value only
// changes when React renders, after the reconnect has run to its end.
const calls = vi.hoisted(() => ({ order: [] as string[] }));
vi.mock("./serverAge", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./serverAge")>();
  return {
    ...actual,
    clearOutdated: () => {
      calls.order.push("clear");
      actual.clearOutdated();
    },
  };
});

import { onWorkspaceChange, watchWorkspace } from "./changes";
import { clearOutdated, reportOutdated, useOutdated } from "./serverAge";

/** Just enough of a WebSocket to accept the client and to drop it. */
class FakeSocket {
  static CONNECTING = 0;
  static OPEN = 1;
  static CLOSING = 2;
  static CLOSED = 3;
  static all: FakeSocket[] = [];

  readyState = FakeSocket.CONNECTING;
  onopen: (() => void) | null = null;
  onmessage: ((event: { data: string }) => void) | null = null;
  onclose: ((event: { code: number; reason: string }) => void) | null = null;

  constructor(readonly url: string) {
    FakeSocket.all.push(this);
  }

  send() {}

  close() {
    this.readyState = FakeSocket.CLOSED;
  }

  accept() {
    this.readyState = FakeSocket.OPEN;
    this.onopen?.();
    this.onmessage?.({ data: JSON.stringify({ type: "connection_ack" }) });
  }

  drop() {
    this.readyState = FakeSocket.CLOSED;
    this.onclose?.({ code: 1006, reason: "" });
  }
}

const settle = () => act(async () => void (await vi.advanceTimersByTimeAsync(0)));

beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal("WebSocket", FakeSocket);
  check.checkServer.mockResolvedValue(undefined);
});

afterEach(() => {
  act(() => clearOutdated());
  vi.useRealTimers();
  vi.unstubAllGlobals();
  FakeSocket.all = [];
});

describe("the check on a reconnect", () => {
  it("is not made for the first connection", async () => {
    const stop = watchWorkspace("w1");
    await settle();
    act(() => FakeSocket.all[0].accept());
    expect(check.checkServer).not.toHaveBeenCalled();
    stop();
  });

  it("is made once when the connection comes back, after the flag came down and before the screens reload", async () => {
    const flag = renderHook(() => useOutdated());
    check.checkServer.mockImplementation(async () => {
      calls.order.push("check");
    });
    const stopListening = onWorkspaceChange((event) => {
      if (event.reloadAll) calls.order.push("reload");
    });
    act(() => reportOutdated(["Tasks"]));
    calls.order.length = 0;

    const stop = watchWorkspace("w1");
    await settle();
    act(() => FakeSocket.all[0].accept());
    act(() => FakeSocket.all[0].drop());
    await act(async () => void (await vi.advanceTimersByTimeAsync(1_000)));
    expect(FakeSocket.all).toHaveLength(2);
    act(() => FakeSocket.all[1].accept());

    expect(check.checkServer).toHaveBeenCalledTimes(1);
    expect(calls.order).toEqual(["clear", "check", "reload"]);
    expect(flag.result.current).toBe(false);
    stop();
    stopListening();
  });
});

/**
 * Whether a run is active on the app's own server: the gate before an update
 * is downloaded and again before it is installed. When it cannot tell, it says
 * a run is active, so nothing is installed under a run.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ invoke: vi.fn(), gql: vi.fn() }));
vi.mock("./api", () => api);

import { localRunActive } from "./localRuns";

const LOCAL = { url: "http://127.0.0.1:51234", token: "local-token", dataDir: "/tmp/h", label: "local" };

const fetchMock = vi.fn();

function answers(body: unknown) {
  fetchMock.mockResolvedValue(new Response(JSON.stringify(body), { status: 200 }));
}

beforeEach(() => {
  vi.stubGlobal("fetch", fetchMock);
  api.invoke.mockImplementation((command: string) =>
    command === "connection" ? Promise.resolve(LOCAL) : Promise.reject(new Error(command)),
  );
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("localRunActive", () => {
  it("asks the app's own server for its running count, with its token", async () => {
    answers({ data: { runnerCapacity: { running: 0 } } });
    await localRunActive();
    expect(api.invoke).toHaveBeenCalledWith("connection");
    expect(api.gql).not.toHaveBeenCalled();
    const [url, init] = fetchMock.mock.calls[0] as [string, RequestInit];
    expect(url).toBe(`${LOCAL.url}/graphql`);
    expect(new Headers(init.headers).get("authorization")).toBe(`Bearer ${LOCAL.token}`);
    expect(String(init.body)).toMatch(/runnerCapacity\s*\{\s*running\s*\}/);
  });

  it("is false when nothing runs", async () => {
    answers({ data: { runnerCapacity: { running: 0 } } });
    expect(await localRunActive()).toBe(false);
  });

  it("is true while a run is running", async () => {
    answers({ data: { runnerCapacity: { running: 2 } } });
    expect(await localRunActive()).toBe(true);
  });

  it("is false when no runner reports its capacity", async () => {
    answers({ data: { runnerCapacity: null } });
    expect(await localRunActive()).toBe(false);
  });

  it("is false when this machine runs no server", async () => {
    api.invoke.mockRejectedValue(new Error("no connection.json"));
    expect(await localRunActive()).toBe(false);
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("is true when the server cannot be reached", async () => {
    fetchMock.mockRejectedValue(new TypeError("Failed to fetch"));
    expect(await localRunActive()).toBe(true);
  });

  it("is true when the answer is not JSON", async () => {
    fetchMock.mockResolvedValue(new Response("<html>bad gateway</html>", { status: 502 }));
    expect(await localRunActive()).toBe(true);
  });

  it("is true when the server answers with errors", async () => {
    answers({ data: null, errors: [{ message: "unauthorized" }] });
    expect(await localRunActive()).toBe(true);
  });
});

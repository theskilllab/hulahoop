/**
 * What the app's own server says about runs: the gate before an update is
 * downloaded and again before it is installed. "Could not ask" is its own
 * answer, never taken for an active run.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ invoke: vi.fn(), gql: vi.fn() }));
vi.mock("./api", () => api);

import { localRuns } from "./localRuns";

const LOCAL = { url: "http://127.0.0.1:51234", token: "local-token", dataDir: "/tmp/h", label: "local" };

const fetchMock = vi.fn();

function answers(body: unknown) {
  fetchMock.mockResolvedValue(new Response(JSON.stringify(body), { status: 200 }));
}

beforeEach(() => {
  vi.stubGlobal("fetch", fetchMock);
  fetchMock.mockReset();
  api.invoke.mockReset();
  api.invoke.mockImplementation((command: string) =>
    command === "connection" ? Promise.resolve(LOCAL) : Promise.reject(new Error(command)),
  );
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("localRuns", () => {
  it("asks the app's own server for its running count, with its token", async () => {
    answers({ data: { runnerCapacity: { running: 0 } } });
    await localRuns();
    expect(api.invoke).toHaveBeenCalledWith("connection");
    expect(api.gql).not.toHaveBeenCalled();
    const [url, init] = fetchMock.mock.calls[0] as [string, RequestInit];
    expect(url).toBe(`${LOCAL.url}/graphql`);
    expect(new Headers(init.headers).get("authorization")).toBe(`Bearer ${LOCAL.token}`);
    expect(String(init.body)).toMatch(/runnerCapacity\s*\{\s*running\s*\}/);
  });

  it("gives up on a server that never answers, so the banner cannot stay at checking", async () => {
    answers({ data: { runnerCapacity: { running: 0 } } });
    await localRuns();
    const [, init] = fetchMock.mock.calls[0] as [string, RequestInit];
    expect(init.signal).toBeInstanceOf(AbortSignal);
  });

  it("is idle when nothing runs", async () => {
    answers({ data: { runnerCapacity: { running: 0 } } });
    expect(await localRuns()).toBe("idle");
  });

  it("is active while a run is running", async () => {
    answers({ data: { runnerCapacity: { running: 2 } } });
    expect(await localRuns()).toBe("active");
  });

  it("is idle when no runner reports its capacity", async () => {
    answers({ data: { runnerCapacity: null } });
    expect(await localRuns()).toBe("idle");
  });

  it("is idle when this machine runs no server", async () => {
    api.invoke.mockRejectedValue(new Error("no connection.json"));
    expect(await localRuns()).toBe("idle");
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("is unreachable when the server cannot be reached", async () => {
    fetchMock.mockRejectedValue(new TypeError("Failed to fetch"));
    expect(await localRuns()).toBe("unreachable");
  });

  it("is unreachable when the request times out", async () => {
    fetchMock.mockRejectedValue(new DOMException("timed out", "TimeoutError"));
    expect(await localRuns()).toBe("unreachable");
  });

  it("is unreachable when the answer is not JSON", async () => {
    fetchMock.mockResolvedValue(new Response("<html>bad gateway</html>", { status: 502 }));
    expect(await localRuns()).toBe("unreachable");
  });

  it("is unreachable when the server answers with errors", async () => {
    answers({ data: null, errors: [{ message: "unauthorized" }] });
    expect(await localRuns()).toBe("unreachable");
  });

  it("is unreachable when the answer has no data", async () => {
    answers({});
    expect(await localRuns()).toBe("unreachable");
  });
});

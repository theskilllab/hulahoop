/**
 * The update flow as the page runs it: what the shell offers, whether the
 * connected server can serve that version, whether a local run is active, and
 * what the banner's state becomes. The shell, the server's schema and the
 * local server are mocked; the comparison of needs and schema is the real one.
 */
import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ invoke: vi.fn(), savedRemote: vi.fn() }));
const shell = vi.hoisted(() => ({ hasShell: vi.fn() }));
const check = vi.hoisted(() => ({ loadSchema: vi.fn(), whenServerLacks: vi.fn() }));
const runs = vi.hoisted(() => ({ localRuns: vi.fn() }));

vi.mock("./api", () => api);
vi.mock("./menu", () => shell);
vi.mock("./serverCheck", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./serverCheck")>()),
  loadSchema: check.loadSchema,
  whenServerLacks: check.whenServerLacks,
}));
vi.mock("./localRuns", () => runs);

type AppUpdate = typeof import("./appUpdate");
let update: AppUpdate;

const HOUR = 60 * 60 * 1000;

const ref = (name: string, kind = "OBJECT") => ({ kind, name, ofType: null });
const list = (of: unknown) => ({ kind: "NON_NULL", name: null, ofType: { kind: "LIST", name: null, ofType: of } });

/** A server's answer about itself; `Issue.title` is left out when `complete` is false. */
function schema(complete: boolean) {
  const issueFields = [{ name: "id", args: [], type: ref("UUID", "SCALAR") }];
  if (complete) issueFields.push({ name: "title", args: [], type: ref("String", "SCALAR") });
  return {
    queryType: { name: "QueryRoot" },
    mutationType: { name: "MutationRoot" },
    subscriptionType: null,
    types: [
      { name: "QueryRoot", fields: [{ name: "issues", args: [], type: list(ref("Issue")) }], inputFields: null },
      { name: "MutationRoot", fields: [], inputFields: null },
      { name: "Issue", fields: issueFields, inputFields: null },
      { name: "UUID", fields: null, inputFields: null },
      { name: "String", fields: null, inputFields: null },
    ],
  };
}

/** What version 0.3.0 needs, as `latest.json` carries it. */
const NEEDS = {
  query: { issues: { fields: { id: {}, title: {} }, screens: ["Tasks"], types: [] } },
  mutation: {},
  subscription: {},
};

const REMOTE = { url: "https://hulahoop.example", token: "t" };

/** The shell's answers by command; `update_check` offers `offer`. */
function shellAnswers(offer: unknown, overrides: Record<string, () => Promise<unknown>> = {}) {
  api.invoke.mockImplementation((command: string) => {
    if (command in overrides) return overrides[command]();
    if (command === "update_check") return Promise.resolve(offer);
    return Promise.resolve(null);
  });
}

function commands(): string[] {
  return api.invoke.mock.calls.map(([command]) => command as string);
}

function state() {
  const { result } = renderHook(() => update.useUpdateState());
  return result.current;
}

beforeEach(async () => {
  vi.resetModules();
  check.whenServerLacks.mockReset();
  check.whenServerLacks.mockReturnValue(() => {});
  shell.hasShell.mockReturnValue(true);
  api.savedRemote.mockReturnValue(null);
  runs.localRuns.mockResolvedValue("idle");
  check.loadSchema.mockResolvedValue(schema(true));
  update = await import("./appUpdate");
});

afterEach(() => {
  vi.useRealTimers();
});

describe("checkForUpdate", () => {
  it("makes an offer of a newer version available", async () => {
    shellAnswers({ version: "0.3.0", needs: NEEDS });
    await update.checkForUpdate();
    expect(state()).toEqual({ kind: "available", version: "0.3.0", serverLacks: false, blocked: null });
  });

  it("stays at none when the shell finds nothing newer", async () => {
    shellAnswers(null);
    await update.checkForUpdate();
    expect(state()).toEqual({ kind: "none" });
  });

  it("asks nothing outside the desktop shell", async () => {
    shell.hasShell.mockReturnValue(false);
    shellAnswers({ version: "0.3.0", needs: NEEDS });
    await update.checkForUpdate();
    expect(api.invoke).not.toHaveBeenCalled();
    expect(state()).toEqual({ kind: "none" });
  });

  it.each(["0.3.0-rc1", "0.3.0-beta.2", "1.0.0-alpha"])("drops the pre-release %s", async (version) => {
    shellAnswers({ version, needs: NEEDS });
    await update.checkForUpdate();
    expect(state()).toEqual({ kind: "none" });
  });

  it("says the server lacks something when a saved remote misses a needed field", async () => {
    api.savedRemote.mockReturnValue(REMOTE);
    check.loadSchema.mockResolvedValue(schema(false));
    shellAnswers({ version: "0.3.0", needs: NEEDS });
    await update.checkForUpdate();
    expect(state()).toMatchObject({ kind: "available", version: "0.3.0", serverLacks: true });
  });

  it("does not flag a saved remote that offers everything", async () => {
    api.savedRemote.mockReturnValue(REMOTE);
    shellAnswers({ version: "0.3.0", needs: NEEDS });
    await update.checkForUpdate();
    expect(check.loadSchema).toHaveBeenCalled();
    expect(state()).toMatchObject({ kind: "available", serverLacks: false });
  });

  it("never asks the app's own server for its schema", async () => {
    check.loadSchema.mockResolvedValue(schema(false));
    shellAnswers({ version: "0.3.0", needs: NEEDS });
    await update.checkForUpdate();
    expect(check.loadSchema).not.toHaveBeenCalled();
    expect(state()).toMatchObject({ kind: "available", serverLacks: false });
  });

  it.each([null, { query: {} }, "nonsense"])("takes needs %j as nothing to compare", async (needs) => {
    api.savedRemote.mockReturnValue(REMOTE);
    check.loadSchema.mockResolvedValue(schema(false));
    shellAnswers({ version: "0.3.0", needs });
    await update.checkForUpdate();
    expect(state()).toMatchObject({ kind: "available", serverLacks: false });
  });

  it("makes no offer when the saved remote's schema cannot be loaded", async () => {
    api.savedRemote.mockReturnValue(REMOTE);
    check.loadSchema.mockResolvedValue(null);
    shellAnswers({ version: "0.3.0", needs: NEEDS });
    await update.checkForUpdate();
    expect(state()).toEqual({ kind: "none" });
  });

  it("leaves the state as it was when the shell's check fails", async () => {
    shellAnswers({ version: "0.3.0", needs: NEEDS });
    await update.checkForUpdate();
    shellAnswers(null, { update_check: () => Promise.reject(new Error("offline")) });
    await update.checkForUpdate();
    expect(state()).toMatchObject({ kind: "available", version: "0.3.0" });
  });
});

describe("dismissUpdate", () => {
  it("hides the offer and silences later checks until the next launch", async () => {
    shellAnswers({ version: "0.3.0", needs: NEEDS });
    await update.checkForUpdate();
    act(() => update.dismissUpdate());
    expect(state()).toEqual({ kind: "none" });
    api.invoke.mockClear();
    await update.checkForUpdate();
    expect(api.invoke).not.toHaveBeenCalled();
    expect(state()).toEqual({ kind: "none" });
  });

  it("lasts only until the page is loaded again", async () => {
    shellAnswers({ version: "0.3.0", needs: NEEDS });
    update.dismissUpdate();
    vi.resetModules();
    update = await import("./appUpdate");
    await update.checkForUpdate();
    expect(state()).toMatchObject({ kind: "available", version: "0.3.0" });
  });
});

describe("installUpdate", () => {
  async function offered() {
    shellAnswers({ version: "0.3.0", needs: NEEDS });
    await update.checkForUpdate();
    api.invoke.mockClear();
  }

  it("downloads, then installs, when no local run is active", async () => {
    await offered();
    await update.installUpdate();
    expect(commands()).toEqual(["update_download", "update_install"]);
  });

  it("is installing while the download runs", async () => {
    await offered();
    let finish!: () => void;
    shellAnswers(null, {
      update_download: () => new Promise<void>((done) => (finish = done)),
      update_install: () => new Promise<void>(() => {}),
    });
    const pending = update.installUpdate();
    await vi.waitFor(() => expect(commands()).toContain("update_download"));
    expect(state()).toEqual({ kind: "installing", version: "0.3.0" });
    finish();
    await Promise.race([pending, new Promise((done) => setTimeout(done, 10))]);
  });

  it("is checking, before anything is downloaded, while the local server is asked", async () => {
    await offered();
    let answer!: (value: string) => void;
    runs.localRuns.mockReturnValue(new Promise((done) => (answer = done)));
    const pending = update.installUpdate();
    expect(state()).toEqual({ kind: "checking", version: "0.3.0" });
    expect(commands()).not.toContain("update_download");
    answer("idle");
    await pending;
    expect(commands()).toEqual(["update_download", "update_install"]);
  });

  it("downloads and installs nothing while a local run is active", async () => {
    await offered();
    runs.localRuns.mockResolvedValue("active");
    await update.installUpdate();
    expect(commands()).not.toContain("update_download");
    expect(commands()).not.toContain("update_install");
    expect(state()).toEqual({ kind: "available", version: "0.3.0", serverLacks: false, blocked: "run" });
  });

  it("does nothing when pressed again while a run blocks the update", async () => {
    await offered();
    runs.localRuns.mockResolvedValue("active");
    await update.installUpdate();
    runs.localRuns.mockClear();
    await update.installUpdate();
    expect(runs.localRuns).not.toHaveBeenCalled();
    expect(commands()).toEqual([]);
    expect(state()).toMatchObject({ kind: "available", blocked: "run" });
  });

  it("says the local server could not be asked, and installs nothing yet", async () => {
    await offered();
    runs.localRuns.mockResolvedValue("unreachable");
    await update.installUpdate();
    expect(commands()).not.toContain("update_download");
    expect(state()).toEqual({ kind: "available", version: "0.3.0", serverLacks: false, blocked: "unreachable" });
  });

  it("installs anyway on the next press while the local server still cannot be asked", async () => {
    await offered();
    runs.localRuns.mockResolvedValue("unreachable");
    await update.installUpdate();
    api.invoke.mockClear();
    await update.installUpdate();
    expect(commands()).toEqual(["update_download", "update_install"]);
  });

  it("still stops for a run that is really active when installing anyway", async () => {
    await offered();
    runs.localRuns.mockResolvedValue("unreachable");
    await update.installUpdate();
    api.invoke.mockClear();
    runs.localRuns.mockResolvedValue("active");
    await update.installUpdate();
    expect(commands()).not.toContain("update_install");
    expect(state()).toMatchObject({ kind: "available", version: "0.3.0", blocked: "run" });
  });

  it("stops before installing when a run starts during the download", async () => {
    await offered();
    runs.localRuns.mockResolvedValueOnce("idle").mockResolvedValue("active");
    await update.installUpdate();
    expect(commands()).toContain("update_download");
    expect(commands()).not.toContain("update_install");
    expect(state()).toMatchObject({ kind: "available", version: "0.3.0", blocked: "run" });
  });

  it("changes what the banner shows on every press", async () => {
    await offered();
    for (const answer of ["unreachable", "active"] as const) {
      const seen: string[] = [];
      runs.localRuns.mockImplementation(() => {
        seen.push(state().kind);
        return Promise.resolve(answer);
      });
      const before = JSON.stringify(state());
      await update.installUpdate();
      expect(seen[0]).toBe("checking");
      expect(JSON.stringify(state())).not.toBe(before);
    }
  });

  it.each(["signature", "download", "install"] as const)("turns a %s failure into failed", async (kind) => {
    await offered();
    const failing = kind === "install" ? "update_install" : "update_download";
    shellAnswers(null, { [failing]: () => Promise.reject({ kind, message: "no" }) });
    await update.installUpdate();
    expect(state()).toEqual({ kind: "failed", version: "0.3.0", reason: kind });
  });

  it("checks again when the shell has no pending update", async () => {
    await offered();
    shellAnswers(
      { version: "0.3.1", needs: NEEDS },
      { update_download: () => Promise.reject({ kind: "none", message: "nothing pending" }) },
    );
    await update.installUpdate();
    await vi.waitFor(() => expect(commands()).toContain("update_check"));
    await vi.waitFor(() => expect(state()).toMatchObject({ kind: "available", version: "0.3.1" }));
  });
});

describe("the offer blocked by a local run", () => {
  async function blockedByRun() {
    shellAnswers({ version: "0.3.0", needs: NEEDS });
    await update.checkForUpdate();
    vi.useFakeTimers();
    runs.localRuns.mockResolvedValue("active");
    await update.installUpdate();
    api.invoke.mockClear();
    runs.localRuns.mockClear();
  }

  it("asks again every RUN_POLL_MS", () => {
    expect(update.RUN_POLL_MS).toBe(5000);
  });

  it("comes back by itself when the run ends, and installs nothing", async () => {
    await blockedByRun();
    runs.localRuns.mockResolvedValue("idle");
    await vi.advanceTimersByTimeAsync(update.RUN_POLL_MS);
    expect(runs.localRuns).toHaveBeenCalled();
    expect(state()).toEqual({ kind: "available", version: "0.3.0", serverLacks: false, blocked: null });
    expect(commands()).not.toContain("update_download");
    expect(commands()).not.toContain("update_install");
  });

  it("keeps waiting while the run is still active", async () => {
    await blockedByRun();
    await vi.advanceTimersByTimeAsync(update.RUN_POLL_MS * 3);
    expect(runs.localRuns.mock.calls.length).toBeGreaterThanOrEqual(2);
    expect(state()).toMatchObject({ kind: "available", blocked: "run" });
    runs.localRuns.mockResolvedValue("idle");
    await vi.advanceTimersByTimeAsync(update.RUN_POLL_MS);
    expect(state()).toMatchObject({ kind: "available", blocked: null });
    expect(commands()).not.toContain("update_install");
  });

  it("says so when the local server stops answering while it waits", async () => {
    await blockedByRun();
    runs.localRuns.mockResolvedValue("unreachable");
    await vi.advanceTimersByTimeAsync(update.RUN_POLL_MS);
    expect(state()).toMatchObject({ kind: "available", blocked: "unreachable" });
  });

  it("stops asking once the offer is dismissed", async () => {
    await blockedByRun();
    update.dismissUpdate();
    await vi.advanceTimersByTimeAsync(update.RUN_POLL_MS * 4);
    expect(runs.localRuns).not.toHaveBeenCalled();
    expect(state()).toEqual({ kind: "none" });
  });

  it("stops asking once the offer has come back", async () => {
    await blockedByRun();
    runs.localRuns.mockResolvedValue("idle");
    await vi.advanceTimersByTimeAsync(update.RUN_POLL_MS);
    runs.localRuns.mockClear();
    await vi.advanceTimersByTimeAsync(update.RUN_POLL_MS * 4);
    expect(runs.localRuns).not.toHaveBeenCalled();
  });
});

describe("checkForUpdate around a press", () => {
  it("leaves the state alone while an install is being checked", async () => {
    shellAnswers({ version: "0.3.0", needs: NEEDS });
    await update.checkForUpdate();
    runs.localRuns.mockReturnValue(new Promise(() => {}));
    void update.installUpdate();
    api.invoke.mockClear();
    expect(await update.checkForUpdate()).toBe(true);
    expect(commands()).not.toContain("update_check");
    expect(state()).toEqual({ kind: "checking", version: "0.3.0" });
  });

  it("keeps the reason when it offers the same version again", async () => {
    shellAnswers({ version: "0.3.0", needs: NEEDS });
    await update.checkForUpdate();
    runs.localRuns.mockResolvedValue("unreachable");
    await update.installUpdate();
    await update.checkForUpdate();
    expect(state()).toMatchObject({ kind: "available", version: "0.3.0", blocked: "unreachable" });
  });

  it("starts a different version with nothing in the way", async () => {
    shellAnswers({ version: "0.3.0", needs: NEEDS });
    await update.checkForUpdate();
    runs.localRuns.mockResolvedValue("unreachable");
    await update.installUpdate();
    shellAnswers({ version: "0.3.1", needs: NEEDS });
    await update.checkForUpdate();
    expect(state()).toEqual({ kind: "available", version: "0.3.1", serverLacks: false, blocked: null });
  });
});

describe("startUpdateChecks", () => {
  it("checks at once and again every four hours until stopped", async () => {
    vi.useFakeTimers();
    shellAnswers(null);
    const stop = update.startUpdateChecks();
    await vi.advanceTimersByTimeAsync(0);
    expect(commands().filter((c) => c === "update_check")).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(4 * HOUR - 1000);
    expect(commands().filter((c) => c === "update_check")).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(1000);
    expect(commands().filter((c) => c === "update_check")).toHaveLength(2);
    stop();
    await vi.advanceTimersByTimeAsync(8 * HOUR);
    expect(commands().filter((c) => c === "update_check")).toHaveLength(2);
  });

  it("retries a failed round after fifteen minutes", async () => {
    vi.useFakeTimers();
    shellAnswers(null, { update_check: () => Promise.reject(new Error("offline")) });
    const stop = update.startUpdateChecks();
    await vi.advanceTimersByTimeAsync(0);
    await vi.advanceTimersByTimeAsync(15 * 60 * 1000);
    expect(commands().filter((c) => c === "update_check")).toHaveLength(2);
    stop();
  });

  it("retries a round whose server could not be asked after fifteen minutes", async () => {
    vi.useFakeTimers();
    api.savedRemote.mockReturnValue(REMOTE);
    check.loadSchema.mockResolvedValue(null);
    shellAnswers({ version: "0.3.0", needs: NEEDS });
    const stop = update.startUpdateChecks();
    await vi.advanceTimersByTimeAsync(0);
    await vi.advanceTimersByTimeAsync(15 * 60 * 1000);
    expect(commands().filter((c) => c === "update_check")).toHaveLength(2);
    stop();
  });
});

/** What `checkServer` does when the server lacks something: calls the listener appUpdate subscribed at load. */
function serverLacksSomething(found: unknown = schema(false)) {
  expect(check.whenServerLacks).toHaveBeenCalledTimes(1);
  const listener = check.whenServerLacks.mock.calls[0][0] as (schema: unknown) => void;
  listener(found);
}

function answer() {
  const { result } = renderHook(() => update.useUpdateAnswer());
  return result.current;
}

function updateChecks(): number {
  return commands().filter((c) => c === "update_check").length;
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((done, fail) => {
    resolve = done;
    reject = fail;
  });
  return { promise, resolve, reject };
}

describe("a server that lacks something the app needs", () => {
  it("subscribes to the server check once, when the module loads, and asks nothing yet", () => {
    expect(check.whenServerLacks).toHaveBeenCalledTimes(1);
    expect(api.invoke).not.toHaveBeenCalled();
    expect(answer()).toBe("unasked");
  });

  it("asks for a newer app at once and offers it, without asking the server again", async () => {
    shellAnswers({ version: "0.3.0", needs: NEEDS });
    serverLacksSomething();
    await vi.waitFor(() => expect(state()).toEqual({ kind: "available", version: "0.3.0", serverLacks: false, blocked: null }));
    expect(updateChecks()).toBe(1);
    expect(answer()).toBe("offered");
    expect(check.loadSchema).not.toHaveBeenCalled();
  });

  it("compares a saved remote against the schema the server check handed over, not a new one", async () => {
    api.savedRemote.mockReturnValue(REMOTE);
    check.loadSchema.mockResolvedValue(schema(false));
    shellAnswers({ version: "0.3.0", needs: NEEDS });
    serverLacksSomething(schema(true));
    await vi.waitFor(() => expect(answer()).toBe("offered"));
    expect(state()).toMatchObject({ kind: "available", version: "0.3.0", serverLacks: false });
    expect(check.loadSchema).not.toHaveBeenCalled();
  });

  it("says the newer app needs a newer server when the handed-over schema lacks what it needs", async () => {
    api.savedRemote.mockReturnValue(REMOTE);
    shellAnswers({ version: "0.3.0", needs: NEEDS });
    serverLacksSomething(schema(false));
    await vi.waitFor(() => expect(state()).toMatchObject({ kind: "available", serverLacks: true }));
    expect(check.loadSchema).not.toHaveBeenCalled();
  });

  it("offers the update again after an earlier Dismiss in this launch", async () => {
    shellAnswers({ version: "0.3.0", needs: NEEDS });
    await update.checkForUpdate();
    act(() => update.dismissUpdate());
    api.invoke.mockClear();
    serverLacksSomething();
    await vi.waitFor(() => expect(state()).toMatchObject({ kind: "available", version: "0.3.0" }));
    expect(updateChecks()).toBe(1);
    expect(answer()).toBe("offered");
  });

  it("answers none when there is no newer app", async () => {
    shellAnswers(null);
    serverLacksSomething();
    await vi.waitFor(() => expect(answer()).toBe("none"));
    expect(state()).toEqual({ kind: "none" });
    expect(updateChecks()).toBe(1);
  });

  it("answers none for a pre-release", async () => {
    shellAnswers({ version: "0.3.0-rc1", needs: NEEDS });
    serverLacksSomething();
    await vi.waitFor(() => expect(answer()).toBe("none"));
    expect(state()).toEqual({ kind: "none" });
  });

  it("is pending while the shell has not answered", async () => {
    const offer = deferred<unknown>();
    shellAnswers(null, { update_check: () => offer.promise });
    serverLacksSomething();
    await vi.waitFor(() => expect(updateChecks()).toBe(1));
    expect(answer()).toBe("pending");
    offer.resolve({ version: "0.3.0", needs: NEEDS });
    await vi.waitFor(() => expect(answer()).toBe("offered"));
  });

  it("answers failed when the shell's check fails, and leaves the state as it was", async () => {
    shellAnswers(null, { update_check: () => Promise.reject(new Error("offline")) });
    serverLacksSomething();
    await vi.waitFor(() => expect(answer()).toBe("failed"));
    expect(state()).toEqual({ kind: "none" });
  });

  it("retries a failed round on the retry schedule, not the four-hour one", async () => {
    vi.useFakeTimers();
    shellAnswers(null);
    const stop = update.startUpdateChecks();
    await vi.advanceTimersByTimeAsync(0);
    expect(updateChecks()).toBe(1);
    shellAnswers(null, { update_check: () => Promise.reject(new Error("offline")) });
    serverLacksSomething();
    await vi.advanceTimersByTimeAsync(0);
    expect(updateChecks()).toBe(2);
    expect(answer()).toBe("failed");
    shellAnswers({ version: "0.3.0", needs: NEEDS });
    await vi.advanceTimersByTimeAsync(update.RETRY_AFTER_MS - 1000);
    expect(updateChecks()).toBe(2);
    await vi.advanceTimersByTimeAsync(1000);
    expect(updateChecks()).toBe(3);
    expect(answer()).toBe("offered");
    expect(state()).toMatchObject({ kind: "available", version: "0.3.0" });
    stop();
  });

  it("asks nothing outside the desktop shell", async () => {
    shell.hasShell.mockReturnValue(false);
    shellAnswers({ version: "0.3.0", needs: NEEDS });
    serverLacksSomething();
    await new Promise((done) => setTimeout(done, 10));
    expect(api.invoke).not.toHaveBeenCalled();
    expect(answer()).toBe("unasked");
  });

  it("leaves an install being checked alone", async () => {
    shellAnswers({ version: "0.3.0", needs: NEEDS });
    await update.checkForUpdate();
    runs.localRuns.mockReturnValue(new Promise(() => {}));
    void update.installUpdate();
    api.invoke.mockClear();
    serverLacksSomething();
    await new Promise((done) => setTimeout(done, 10));
    expect(updateChecks()).toBe(0);
    expect(state()).toEqual({ kind: "checking", version: "0.3.0" });
  });

  it("lets the newest round publish: a scheduled round it overtook publishes nothing", async () => {
    const slow = deferred<unknown>();
    api.invoke.mockImplementationOnce(() => slow.promise);
    const scheduled = update.checkForUpdate();
    shellAnswers(null);
    serverLacksSomething();
    await vi.waitFor(() => expect(answer()).toBe("none"));
    slow.resolve({ version: "0.3.0", needs: NEEDS });
    expect(await scheduled).toBe(true);
    expect(state()).toEqual({ kind: "none" });
    expect(answer()).toBe("none");
  });

  it("checks no more than the schedule while the server lacks nothing", async () => {
    vi.useFakeTimers();
    shellAnswers(null);
    const stop = update.startUpdateChecks();
    await vi.advanceTimersByTimeAsync(4 * HOUR - 1000);
    expect(updateChecks()).toBe(1);
    expect(answer()).toBe("none");
    stop();
  });
});

describe("the answer of a scheduled round", () => {
  it("is offered when the shell offers a newer version", async () => {
    shellAnswers({ version: "0.3.0", needs: NEEDS });
    await update.checkForUpdate();
    expect(answer()).toBe("offered");
  });

  it("is failed when the shell's check fails", async () => {
    shellAnswers(null, { update_check: () => Promise.reject(new Error("offline")) });
    expect(await update.checkForUpdate()).toBe(false);
    expect(answer()).toBe("failed");
  });

  it("is left alone by Dismiss", async () => {
    shellAnswers({ version: "0.3.0", needs: NEEDS });
    await update.checkForUpdate();
    act(() => update.dismissUpdate());
    expect(answer()).toBe("offered");
  });
});

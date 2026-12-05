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
const check = vi.hoisted(() => ({ loadSchema: vi.fn() }));
const runs = vi.hoisted(() => ({ localRunActive: vi.fn() }));

vi.mock("./api", () => api);
vi.mock("./menu", () => shell);
vi.mock("./serverCheck", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./serverCheck")>()),
  loadSchema: check.loadSchema,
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
  shell.hasShell.mockReturnValue(true);
  api.savedRemote.mockReturnValue(null);
  runs.localRunActive.mockResolvedValue(false);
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
    expect(state()).toEqual({ kind: "available", version: "0.3.0", serverLacks: false, localRun: false });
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

  it("downloads and installs nothing while a local run is active", async () => {
    await offered();
    runs.localRunActive.mockResolvedValue(true);
    await update.installUpdate();
    expect(commands()).not.toContain("update_download");
    expect(commands()).not.toContain("update_install");
    expect(state()).toMatchObject({ kind: "available", version: "0.3.0", localRun: true });
  });

  it("stops before installing when a run starts during the download", async () => {
    await offered();
    runs.localRunActive.mockResolvedValueOnce(false).mockResolvedValue(true);
    await update.installUpdate();
    expect(commands()).toContain("update_download");
    expect(commands()).not.toContain("update_install");
    expect(state()).toMatchObject({ kind: "available", version: "0.3.0", localRun: true });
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

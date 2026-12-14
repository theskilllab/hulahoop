/**
 * The release's notes as the update store carries them: they come with the
 * offer, reach the banner through `useOfferedNotes`, and are saved for after
 * the restart once the download succeeded. The shell and the local server are
 * mocked as in `appUpdate.test.ts`; `saveNotes` is a spy over the real module.
 */
import { renderHook } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ invoke: vi.fn(), savedRemote: vi.fn() }));
const shell = vi.hoisted(() => ({ hasShell: vi.fn() }));
const check = vi.hoisted(() => ({ loadSchema: vi.fn(), whenServerLacks: vi.fn() }));
const runs = vi.hoisted(() => ({ localRuns: vi.fn() }));
const notes = vi.hoisted(() => ({ saveNotes: vi.fn() }));

vi.mock("./api", () => api);
vi.mock("./menu", () => shell);
vi.mock("./serverCheck", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./serverCheck")>()),
  loadSchema: check.loadSchema,
  whenServerLacks: check.whenServerLacks,
}));
vi.mock("./localRuns", () => runs);
vi.mock("./releaseNotes", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./releaseNotes")>()),
  saveNotes: notes.saveNotes,
}));

type AppUpdate = typeof import("./appUpdate");
let update: AppUpdate;

const NOTES = "Faster boards.\n\n- Cards run edge to edge";

function shellAnswers(offer: unknown, overrides: Record<string, () => Promise<unknown>> = {}) {
  api.invoke.mockImplementation((command: string) => {
    if (command in overrides) return overrides[command]();
    if (command === "update_check") return Promise.resolve(offer);
    return Promise.resolve(null);
  });
}

function offeredNotes() {
  const { result } = renderHook(() => update.useOfferedNotes());
  return result.current;
}

beforeEach(async () => {
  vi.resetModules();
  check.whenServerLacks.mockReturnValue(() => {});
  shell.hasShell.mockReturnValue(true);
  api.savedRemote.mockReturnValue(null);
  runs.localRuns.mockResolvedValue("idle");
  update = await import("./appUpdate");
});

describe("useOfferedNotes", () => {
  it("is null before anything is offered", () => {
    expect(offeredNotes()).toBeNull();
  });

  it("carries the offer's notes", async () => {
    shellAnswers({ version: "0.1.5", needs: null, notes: NOTES });
    await update.checkForUpdate();
    expect(offeredNotes()).toBe(NOTES);
  });

  it.each([["blank", "   "], ["missing", undefined], ["null", null], ["not text", 42]])("is null for %s notes", async (_name, value) => {
    shellAnswers({ version: "0.1.5", needs: null, notes: value });
    await update.checkForUpdate();
    expect(offeredNotes()).toBeNull();
  });

  it("is cleared by Dismiss", async () => {
    shellAnswers({ version: "0.1.5", needs: null, notes: NOTES });
    await update.checkForUpdate();
    update.dismissUpdate();
    expect(offeredNotes()).toBeNull();
  });

  it("is cleared when a later round finds nothing newer", async () => {
    shellAnswers({ version: "0.1.5", needs: null, notes: NOTES });
    await update.checkForUpdate();
    shellAnswers(null);
    await update.checkForUpdate();
    expect(offeredNotes()).toBeNull();
  });

  it("leaves the banner's state as it was", async () => {
    shellAnswers({ version: "0.1.5", needs: null, notes: NOTES });
    await update.checkForUpdate();
    const { result } = renderHook(() => update.useUpdateState());
    expect(result.current).toEqual({ kind: "available", version: "0.1.5", serverLacks: false, blocked: null });
  });
});

describe("installUpdate saves the notes", () => {
  async function offered(offerNotes: unknown = NOTES, overrides: Record<string, () => Promise<unknown>> = {}) {
    shellAnswers({ version: "0.1.5", needs: null, notes: offerNotes }, overrides);
    await update.checkForUpdate();
  }

  it("after a successful download, before the install", async () => {
    await offered();
    const order: string[] = [];
    notes.saveNotes.mockImplementation(() => order.push("save"));
    api.invoke.mockImplementation((command: string) => {
      order.push(command);
      return Promise.resolve(null);
    });
    await update.installUpdate();
    expect(notes.saveNotes).toHaveBeenCalledExactlyOnceWith("0.1.5", NOTES);
    expect(order).toEqual(["update_download", "save", "update_install"]);
  });

  it("as no notes when the offer had none, so older notes are removed", async () => {
    await offered("  ");
    await update.installUpdate();
    expect(notes.saveNotes).toHaveBeenCalledExactlyOnceWith("0.1.5", null);
  });

  it("not when a local run stops the press before the download", async () => {
    await offered();
    runs.localRuns.mockResolvedValue("active");
    await update.installUpdate();
    expect(notes.saveNotes).not.toHaveBeenCalled();
  });

  it("not when the download fails", async () => {
    await offered(NOTES, { update_download: () => Promise.reject({ kind: "download", message: "offline" }) });
    await update.installUpdate();
    expect(notes.saveNotes).not.toHaveBeenCalled();
  });

  it("not when the signature does not match", async () => {
    await offered(NOTES, { update_download: () => Promise.reject({ kind: "signature", message: "bad" }) });
    await update.installUpdate();
    expect(notes.saveNotes).not.toHaveBeenCalled();
  });
});

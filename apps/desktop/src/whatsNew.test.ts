/**
 * The "What's new" store: which version is running, whether the line after
 * an update shows, and what the menu item opens. The shell is mocked; the
 * saved notes are the real `releaseNotes` module over jsdom's `localStorage`.
 * Each test loads the store afresh, as a start of the app does.
 */
import { act, renderHook } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ invoke: vi.fn() }));
const kind = vi.hoisted(() => ({ current: "desktop" as "none" | "desktop" | "mobile" }));

vi.mock("./api", async (importOriginal) => ({ ...(await importOriginal<typeof import("./api")>()), invoke: api.invoke }));
vi.mock("./shell", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./shell")>()),
  shellKind: () => kind.current,
  hasDesktopShell: () => kind.current === "desktop",
  isMobileShell: () => kind.current === "mobile",
}));

type Store = typeof import("./whatsNew");
let store: Store;

const NOTES = "Faster boards.\n\n- Cards run edge to edge";
const PAGE = "https://github.com/theskilllab/hulahoop/releases/tag/v0.1.5";

function running(version: string) {
  api.invoke.mockImplementation((command: string) => Promise.resolve(command === "app_version" ? version : null));
}

function saved(version: string, notes: string) {
  localStorage.setItem("hulahoop.releaseNotes", JSON.stringify({ version, notes }));
}

/** A new start of the app: the store is loaded again; `localStorage` stays. */
async function start(): Promise<Store> {
  vi.resetModules();
  store = await import("./whatsNew");
  await store.startWhatsNew();
  return store;
}

function current() {
  const { result } = renderHook(() => store.useWhatsNew());
  return result.current;
}

function commands(): string[] {
  return api.invoke.mock.calls.map(([command]) => command as string);
}

beforeEach(() => {
  localStorage.clear();
  kind.current = "desktop";
  running("0.1.5");
});

describe("startWhatsNew", () => {
  it.each(["none", "mobile"] as const)("asks nothing and shows nothing in the %s shell", async (shell) => {
    kind.current = shell;
    saved("0.1.5", NOTES);
    await start();
    expect(commands()).not.toContain("app_version");
    expect(current()).toEqual({ shown: null, installed: null, updatedTo: null });
  });

  it("knows the running version from the desktop shell", async () => {
    await start();
    expect(current()).toMatchObject({ installed: "0.1.5", shown: null });
  });

  it("asks the shell once when called twice", async () => {
    await start();
    await store.startWhatsNew();
    expect(commands().filter((command) => command === "app_version")).toHaveLength(1);
  });

  it("says Updated to on the first start with the installed version's notes, and not on the next", async () => {
    saved("0.1.5", NOTES);
    await start();
    expect(current().updatedTo).toBe("0.1.5");
    await start();
    expect(current().updatedTo).toBeNull();
  });

  it("says nothing when the saved notes are for another version", async () => {
    saved("0.1.6", NOTES);
    await start();
    expect(current().updatedTo).toBeNull();
  });

  it("says nothing with no notes saved", async () => {
    await start();
    expect(current().updatedTo).toBeNull();
  });

  it("never rejects when the shell cannot be asked", async () => {
    api.invoke.mockRejectedValue(new Error("no such command"));
    vi.resetModules();
    store = await import("./whatsNew");
    await expect(store.startWhatsNew()).resolves.toBeUndefined();
    expect(current()).toEqual({ shown: null, installed: null, updatedTo: null });
  });
});

describe("dismissUpdated", () => {
  it("removes the line", async () => {
    saved("0.1.5", NOTES);
    await start();
    act(() => store.dismissUpdated());
    expect(current().updatedTo).toBeNull();
  });
});

describe("openInstalledNotes", () => {
  it("shows the dialog when the installed version's notes are saved", async () => {
    saved("0.1.5", NOTES);
    await start();
    act(() => store.openInstalledNotes());
    expect(current().shown).toBe("installed");
    expect(commands()).not.toContain("open_url");
  });

  it("opens the release page in the browser when no notes are saved", async () => {
    await start();
    act(() => store.openInstalledNotes());
    expect(current().shown).toBeNull();
    expect(api.invoke).toHaveBeenCalledWith("open_url", { url: PAGE });
  });

  it("opens the release page when the saved notes are for another version", async () => {
    saved("0.1.6", NOTES);
    await start();
    act(() => store.openInstalledNotes());
    expect(current().shown).toBeNull();
    expect(api.invoke).toHaveBeenCalledWith("open_url", { url: PAGE });
  });

  it("does nothing before the version is known", async () => {
    kind.current = "none";
    await start();
    act(() => store.openInstalledNotes());
    expect(current().shown).toBeNull();
    expect(commands()).not.toContain("open_url");
  });

  it("does not take the line away", async () => {
    saved("0.1.5", NOTES);
    await start();
    act(() => store.openInstalledNotes());
    expect(current().updatedTo).toBe("0.1.5");
  });
});

describe("openOfferNotes and closeWhatsNew", () => {
  it("show the offer's notes and close the dialog", async () => {
    await start();
    act(() => store.openOfferNotes());
    expect(current().shown).toBe("offer");
    act(() => store.closeWhatsNew());
    expect(current().shown).toBeNull();
  });
});

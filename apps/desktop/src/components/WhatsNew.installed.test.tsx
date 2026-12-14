/**
 * "What's new" after an update: the one-time "Updated to …" line in the
 * banner's row, the menu's "What's New", and what both do when no notes were
 * saved. The update store is mocked; the "What's new" store, the saved notes
 * (jsdom's `localStorage`), the connection and the server's age are the real
 * ones, loaded afresh for every test as a start of the app does.
 */
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

const updates = vi.hoisted(() => ({
  useUpdateState: vi.fn(),
  useOfferedNotes: vi.fn(),
  installUpdate: vi.fn(),
  dismissUpdate: vi.fn(),
  startUpdateChecks: vi.fn(),
  checkForUpdate: vi.fn(),
}));
const api = vi.hoisted(() => ({ invoke: vi.fn() }));
const kind = vi.hoisted(() => ({ current: "desktop" as "none" | "desktop" | "mobile" }));

vi.mock("../appUpdate", () => updates);
vi.mock("../api", async (importOriginal) => ({ ...(await importOriginal<typeof import("../api")>()), invoke: api.invoke }));
vi.mock("../shell", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../shell")>()),
  shellKind: () => kind.current,
  hasDesktopShell: () => kind.current === "desktop",
  isMobileShell: () => kind.current === "mobile",
}));

// jsdom has <dialog> but not its modal methods.
beforeAll(() => {
  HTMLDialogElement.prototype.showModal = function showModal(this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
  HTMLDialogElement.prototype.close = function close(this: HTMLDialogElement) {
    this.removeAttribute("open");
  };
});

const INSTALLED = "Boards that breathe.\n\n- Cards run edge to edge";
const NEWER = "Even newer things.\n\n- Something else";
const PAGE = "https://github.com/theskilllab/hulahoop/releases/tag/v0.1.5";

function saved(version: string, notes: string) {
  localStorage.setItem("hulahoop.releaseNotes", JSON.stringify({ version, notes }));
}

beforeEach(() => {
  localStorage.clear();
  kind.current = "desktop";
  api.invoke.mockImplementation((command: string) => Promise.resolve(command === "app_version" ? "0.1.5" : null));
  updates.startUpdateChecks.mockReturnValue(() => {});
  updates.useUpdateState.mockReturnValue({ kind: "none" });
  updates.useOfferedNotes.mockReturnValue(null);
});

/**
 * A start of the app: the banner and the dialog's owner on fresh modules.
 * `before` runs on those modules first, to lose the connection or report an
 * outdated server.
 */
async function start(before?: (modules: { connection: typeof import("../connection"); age: typeof import("../serverAge") }) => void) {
  vi.resetModules();
  const connection = await import("../connection");
  const age = await import("../serverAge");
  before?.({ connection, age });
  const { UpdateBanner } = await import("./UpdateBanner");
  const { WhatsNew } = await import("./WhatsNew");
  const view = render(
    <>
      <UpdateBanner />
      <WhatsNew />
    </>,
  );
  await act(async () => {});
  return view;
}

function line(): HTMLElement | null {
  return screen.queryAllByRole("status").find((row) => row.textContent?.includes("Updated to")) ?? null;
}

function menu(id: string) {
  act(() => {
    window.dispatchEvent(new CustomEvent("hulahoop:menu", { detail: id }));
  });
}

function dialog(): HTMLElement {
  return screen.getByRole("dialog", { name: "What's new in 0.1.5" });
}

function footer(): string[] {
  return [...dialog().querySelectorAll(".settings-actions button")].map((button) => button.textContent ?? "");
}

describe("the line after updating", () => {
  it("says Updated to on the first start of the new version, with What's new and Dismiss, in the banner's row", async () => {
    saved("0.1.5", INSTALLED);
    await start();
    const row = line();
    expect(row).not.toBeNull();
    expect(row!.classList.contains("conn-banner")).toBe(true);
    expect(row!.classList.contains("update-banner")).toBe(true);
    const words = [...row!.querySelectorAll("button")].reduce((rest, b) => rest.replace(b.textContent ?? "", ""), row!.textContent ?? "");
    expect(words.trim()).toBe("Updated to 0.1.5.");
    expect(within(row!).getAllByRole("button").map((b) => b.textContent)).toEqual(["What's new", "Dismiss"]);
  });

  it("opens the installed version's notes, with Close only, and stays", async () => {
    saved("0.1.5", INSTALLED);
    await start();
    fireEvent.click(within(line()!).getByRole("button", { name: "What's new" }));
    expect(within(dialog()).getByText("Boards that breathe.")).toBeTruthy();
    expect(footer()).toEqual(["Close"]);
    expect(line()).not.toBeNull();
  });

  it("is gone after Dismiss", async () => {
    saved("0.1.5", INSTALLED);
    await start();
    fireEvent.click(within(line()!).getByRole("button", { name: "Dismiss" }));
    expect(line()).toBeNull();
  });

  it("is gone on the next start, dismissed or not", async () => {
    saved("0.1.5", INSTALLED);
    const first = await start();
    expect(line()).not.toBeNull();
    first.unmount();
    await start();
    expect(line()).toBeNull();
  });

  it("gives the row to a lost connection", async () => {
    saved("0.1.5", INSTALLED);
    await start(({ connection }) => connection.publishConnection("down"));
    expect(line()).toBeNull();
  });

  it("gives the row to a newer offer", async () => {
    saved("0.1.5", INSTALLED);
    updates.useUpdateState.mockReturnValue({ kind: "available", version: "0.1.6", serverLacks: false, blocked: null });
    await start();
    expect(line()).toBeNull();
    expect(screen.getByRole("status").textContent).toContain("Version 0.1.6 is available.");
  });

  it("gives the row to the connection banner while the server lacks something", async () => {
    saved("0.1.5", INSTALLED);
    await start(({ age }) => age.reportOutdated(["Tasks"]));
    expect(line()).toBeNull();
  });

  it("is not shown when the update brought no notes", async () => {
    await start();
    expect(line()).toBeNull();
  });
});

describe("the menu's What's New", () => {
  it("opens the dialog with the installed version's notes and Close only", async () => {
    saved("0.1.5", INSTALLED);
    await start();
    menu("whatsnew");
    expect(within(dialog()).getByText("Boards that breathe.")).toBeTruthy();
    expect(footer()).toEqual(["Close"]);
  });

  it("shows the installed version's notes, not the newer offer's", async () => {
    saved("0.1.5", INSTALLED);
    updates.useUpdateState.mockReturnValue({ kind: "available", version: "0.1.6", serverLacks: false, blocked: null });
    updates.useOfferedNotes.mockReturnValue(NEWER);
    await start();
    menu("whatsnew");
    expect(within(dialog()).getByText("Boards that breathe.")).toBeTruthy();
    expect(dialog().textContent).not.toContain("Even newer things.");
    expect(footer()).toEqual(["Close"]);
    expect(screen.queryByRole("dialog", { name: "What's new in 0.1.6" })).toBeNull();
  });

  it("opens the release page in the browser when no notes were saved", async () => {
    await start();
    menu("whatsnew");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(api.invoke).toHaveBeenCalledWith("open_url", { url: PAGE });
  });

  it("ignores other menu commands", async () => {
    saved("0.1.5", INSTALLED);
    await start();
    menu("settings");
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("Close closes the dialog", async () => {
    saved("0.1.5", INSTALLED);
    await start();
    menu("whatsnew");
    fireEvent.click(within(dialog()).getByText("Close", { selector: ".settings-actions button" }));
    expect(screen.queryByRole("dialog")).toBeNull();
  });
});

describe("with no notes", () => {
  it("shows no banner link, no line, and the menu opens the release page", async () => {
    updates.useUpdateState.mockReturnValue({ kind: "available", version: "0.1.6", serverLacks: false, blocked: null });
    await start();
    expect(screen.queryByRole("button", { name: "What's new" })).toBeNull();
    expect(line()).toBeNull();
    menu("whatsnew");
    expect(api.invoke).toHaveBeenCalledWith("open_url", { url: PAGE });
  });
});

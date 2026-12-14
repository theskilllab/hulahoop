/**
 * "What's new" before an update: the banner's link, and the dialog it opens
 * with the offered release's notes and the banner's own restart button. The
 * update store is mocked (its flow is tested in `appUpdate.test.ts`); the
 * "What's new" store, the saved notes and the connection are the real ones,
 * loaded afresh for every test as a start of the app does.
 */
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import css from "../styles.css?raw";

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

const NOTES = "Boards that breathe.\n\n## Highlights\n\n- Cards run edge to edge\n- A quieter inbox";
const LOCAL_RUN = "A local run is active; it installs when the run has finished.";
const NEEDS_SERVER = "Version 0.1.5 needs a newer server. Update the server first.";
const available = (extra: object = {}) => ({ kind: "available", version: "0.1.5", serverLacks: false, blocked: null, ...extra });

beforeEach(() => {
  localStorage.clear();
  kind.current = "desktop";
  api.invoke.mockImplementation((command: string) => Promise.resolve(command === "app_version" ? "0.1.4" : null));
  updates.startUpdateChecks.mockReturnValue(() => {});
  updates.installUpdate.mockResolvedValue(undefined);
  updates.useUpdateState.mockReturnValue(available());
  updates.useOfferedNotes.mockReturnValue(NOTES);
});

/** The banner and the dialog's owner, as `main.tsx` and `App` mount them. */
async function mount() {
  vi.resetModules();
  const { UpdateBanner } = await import("./UpdateBanner");
  const { WhatsNew } = await import("./WhatsNew");
  const tree = () => (
    <>
      <UpdateBanner />
      <WhatsNew />
    </>
  );
  const view = render(tree());
  await act(async () => {});
  return { ...view, again: () => view.rerender(tree()) };
}

function bannerButtons(): string[] {
  return within(screen.getByRole("status"))
    .queryAllByRole("button")
    .map((button) => button.textContent ?? "");
}

function dialog(): HTMLElement {
  return screen.getByRole("dialog", { name: "What's new in 0.1.5" });
}

/** The buttons at the dialog's foot, without the close icon in its head. */
function footer(): string[] {
  return [...dialog().querySelectorAll(".settings-actions button")].map((button) => button.textContent ?? "");
}

function openFromBanner() {
  fireEvent.click(within(screen.getByRole("status")).getByRole("button", { name: "What's new" }));
}

describe("the banner's What's new", () => {
  it("shows beside Restart to update when the offer has notes", async () => {
    await mount();
    expect(bannerButtons()).toEqual(["What's new", "Restart to update", "Dismiss"]);
  });

  it("opens the dialog with the summary and the highlights", async () => {
    await mount();
    openFromBanner();
    const shown = dialog();
    expect(shown.classList.contains("settings-dialog")).toBe(true);
    expect(within(shown).getByText("Boards that breathe.")).toBeTruthy();
    expect(within(shown).getByRole("heading", { name: "Highlights" })).toBeTruthy();
    expect(within(shown).getByText("Cards run edge to edge")).toBeTruthy();
    expect(within(shown).getByText("A quieter inbox")).toBeTruthy();
  });

  it.each([
    ["needs a newer server", available({ serverLacks: true })],
    ["a local run", available({ blocked: "run" })],
    ["checking", { kind: "checking", version: "0.1.5" }],
    ["failed", { kind: "failed", version: "0.1.5", reason: "download" }],
  ])("still shows while %s", async (_name, state) => {
    updates.useUpdateState.mockReturnValue(state);
    await mount();
    expect(bannerButtons()[0]).toBe("What's new");
  });

  it("is not shown when the offer has no notes", async () => {
    updates.useOfferedNotes.mockReturnValue(null);
    await mount();
    expect(bannerButtons()).toEqual(["Restart to update", "Dismiss"]);
  });
});

describe("the dialog before the update", () => {
  it("restarts to update as the banner's button does", async () => {
    await mount();
    openFromBanner();
    expect(footer()).toEqual(["Restart to update", "Close"]);
    fireEvent.click(within(dialog()).getByRole("button", { name: "Restart to update" }));
    expect(updates.installUpdate).toHaveBeenCalledOnce();
  });

  it("adds no note to a plain offer", async () => {
    await mount();
    openFromBanner();
    expect(dialog().textContent).not.toContain("is available.");
  });

  it("waits while a local run is active, as the banner does: no install, the banner's reason, Close only", async () => {
    updates.useUpdateState.mockReturnValue(available({ blocked: "run" }));
    await mount();
    openFromBanner();
    expect(footer()).toEqual(["Close"]);
    expect(within(dialog()).queryByRole("button", { name: /update|install/i })).toBeNull();
    expect(dialog().textContent).toContain(LOCAL_RUN);
  });

  it("says the server needs updating first and offers Update anyway", async () => {
    updates.useUpdateState.mockReturnValue(available({ serverLacks: true }));
    await mount();
    expect(bannerButtons()).toEqual(["What's new", "Update anyway", "Dismiss"]);
    openFromBanner();
    expect(footer()).toEqual(["Update anyway", "Close"]);
    expect(dialog().textContent).toContain(NEEDS_SERVER);
    fireEvent.click(within(dialog()).getByRole("button", { name: "Update anyway" }));
    expect(updates.installUpdate).toHaveBeenCalledOnce();
  });

  it("offers Install anyway when the local server could not be asked", async () => {
    updates.useUpdateState.mockReturnValue(available({ blocked: "unreachable" }));
    await mount();
    openFromBanner();
    expect(footer()).toEqual(["Install anyway", "Close"]);
  });

  it("stays open and follows the state after the press", async () => {
    const view = await mount();
    openFromBanner();
    updates.useUpdateState.mockReturnValue({ kind: "installing", version: "0.1.5" });
    view.again();
    expect(dialog().textContent).toContain("Downloading version 0.1.5…");
    expect(footer()).toEqual(["Close"]);
    updates.useUpdateState.mockReturnValue({ kind: "failed", version: "0.1.5", reason: "download" });
    view.again();
    expect(footer()).toEqual(["Try again", "Close"]);
  });

  it("closes itself when the offer goes", async () => {
    const view = await mount();
    openFromBanner();
    updates.useUpdateState.mockReturnValue({ kind: "none" });
    updates.useOfferedNotes.mockReturnValue(null);
    view.again();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("Close closes it and installs nothing", async () => {
    await mount();
    openFromBanner();
    fireEvent.click(within(dialog()).getByText("Close", { selector: ".settings-actions button" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(updates.installUpdate).not.toHaveBeenCalled();
  });

  it("links Full release notes to the release's page, opened in the browser", async () => {
    await mount();
    openFromBanner();
    const link = within(dialog()).getByRole("link", { name: "Full release notes" });
    expect(link.getAttribute("href")).toBe("https://github.com/theskilllab/hulahoop/releases/tag/v0.1.5");
    expect(link.getAttribute("target")).toBe("_blank");
  });
});

describe("long notes", () => {
  it("sit in the dialog's scrolling content, which cannot grow past the window", async () => {
    updates.useOfferedNotes.mockReturnValue(Array.from({ length: 200 }, (_, i) => `- Change ${i + 1}`).join("\n"));
    await mount();
    openFromBanner();
    const content = dialog().querySelector(".settings-content");
    expect(content).not.toBeNull();
    expect(within(content as HTMLElement).getByText("Change 200")).toBeTruthy();
    expect(/\.settings-dialog\s*\{[^}]*max-height:\s*min\([^;]*100dvh/.test(css)).toBe(true);
    expect(/\.settings-content\s*\{[^}]*overflow-y:\s*auto/.test(css)).toBe(true);
  });
});

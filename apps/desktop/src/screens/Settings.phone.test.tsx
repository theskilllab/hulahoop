/** Settings at a phone's width are Lumi's notes, the theme and sounds; the Mac keeps all five Personal blocks. */
import { render, screen } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({
  loadGithubAccount: vi.fn(),
  setGithubToken: vi.fn(),
  clearGithubToken: vi.fn(),
  loadModels: vi.fn(),
  setWorkspaceLumi: vi.fn(),
  updateWorkspace: vi.fn(),
  loadMe: vi.fn(),
  loadMembers: vi.fn(),
  loadRegistration: vi.fn(),
  setRegistration: vi.fn(),
  setMemberRole: vi.fn(),
  removeMember: vi.fn(),
  createInvite: vi.fn(),
  loadApiTokens: vi.fn(),
  createApiToken: vi.fn(),
  revokeApiToken: vi.fn(),
  savedRemote: vi.fn(),
  signOut: vi.fn(),
}));
vi.mock("../api", () => api);
vi.mock("../routineApi", () => ({ setWorkspaceTimeZone: vi.fn() }));
const notesApi = vi.hoisted(() => ({ loadMyNotes: vi.fn(), forgetNote: vi.fn() }));
vi.mock("../notesApi", () => notesApi);

import { atPhoneWidth, resetWidth } from "../test/device";
import { loadShell } from "../shell";
import Settings from "./Settings";

const workspace = { id: "w1", name: "Northwind", slug: "northwind", defaultPrefix: "NW", lumiHarness: "pi", lumiModel: "m1", timeZone: null };

function renderSettings() {
  render(<Settings workspace={workspace} initialTab="personal" workspaceTab={false} onChanged={async () => undefined} onClose={() => undefined} />);
}

beforeAll(() => {
  HTMLDialogElement.prototype.showModal = function showModal(this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
  HTMLDialogElement.prototype.show = function show(this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
  HTMLDialogElement.prototype.close = function close(this: HTMLDialogElement) {
    this.removeAttribute("open");
  };
});

beforeEach(() => {
  api.loadGithubAccount.mockResolvedValue(null);
  api.loadModels.mockResolvedValue([]);
  api.loadApiTokens.mockResolvedValue([]);
  api.savedRemote.mockReturnValue(null);
  notesApi.loadMyNotes.mockResolvedValue([]);
});
afterEach(() => resetWidth());

describe("Settings on a phone", () => {
  beforeEach(() => atPhoneWidth());

  it("shows what Lumi remembers, the themes and Play sounds", async () => {
    renderSettings();
    expect(await screen.findByText("What Lumi remembers about you")).toBeTruthy();
    expect(screen.getByRole("radiogroup", { name: "Theme" })).toBeTruthy();
    expect(screen.getByLabelText("Play sounds")).toBeTruthy();
  });

  it("shows neither the GitHub account nor API tokens, and never loads them", () => {
    renderSettings();
    expect(screen.queryByText("GitHub account")).toBeNull();
    expect(screen.queryByText("API tokens")).toBeNull();
    expect(screen.queryByLabelText("Personal access token")).toBeNull();
    expect(api.loadGithubAccount).not.toHaveBeenCalled();
    expect(api.loadApiTokens).not.toHaveBeenCalled();
  });
});

describe("Settings at the Mac width", () => {
  it("shows the GitHub account, API tokens, what Lumi remembers, the themes and Play sounds", async () => {
    renderSettings();
    expect(await screen.findByText("GitHub account")).toBeTruthy();
    expect(await screen.findByText("What Lumi remembers about you")).toBeTruthy();
    expect(screen.getByText("API tokens")).toBeTruthy();
    expect(screen.getByRole("radiogroup", { name: "Theme" })).toBeTruthy();
    expect(screen.getByLabelText("Play sounds")).toBeTruthy();
  });
});

const shellWindow = window as unknown as { __TAURI_INTERNALS__?: { invoke: (command: string) => Promise<unknown> } };

/** The mobile shell, as the app sees it once `loadShell` has asked. */
async function inMobileShell() {
  shellWindow.__TAURI_INTERNALS__ = {
    invoke: (command: string) => (command === "shell_info" ? Promise.resolve({ kind: "mobile" }) : Promise.reject(new Error(command))),
  };
  await loadShell();
}

describe("Settings' theme text on a phone", () => {
  beforeEach(async () => {
    atPhoneWidth();
    await inMobileShell();
  });
  afterEach(() => {
    delete shellWindow.__TAURI_INTERNALS__;
  });

  it("names the iPhone, not the Mac", async () => {
    renderSettings();
    expect(await screen.findByText("Switches between Default Light and Default Dark with your iPhone.")).toBeTruthy();
    expect(screen.getByText(/Saved on this iPhone\./)).toBeTruthy();
    expect(screen.queryByText(/with your Mac/)).toBeNull();
    expect(screen.queryByText(/Saved on this Mac/)).toBeNull();
  });

  it("still shows Play sounds", () => {
    renderSettings();
    expect(screen.getByLabelText("Play sounds")).toBeTruthy();
  });
});

describe("Settings' theme text with no shell", () => {
  it("names the Mac", async () => {
    renderSettings();
    expect(await screen.findByText("Switches between Default Light and Default Dark with your Mac.")).toBeTruthy();
    expect(screen.getByText(/Saved on this Mac\./)).toBeTruthy();
  });
});

describe("Settings' layer on a phone", () => {
  beforeEach(() => atPhoneWidth());

  it("opens without a modal, so the tab bar stays over it", () => {
    const showModal = vi.spyOn(HTMLDialogElement.prototype, "showModal");
    const show = vi.spyOn(HTMLDialogElement.prototype, "show");
    renderSettings();
    expect(showModal).not.toHaveBeenCalled();
    expect(show).toHaveBeenCalled();
    expect(document.querySelector(".settings-dialog")?.hasAttribute("open")).toBe(true);
  });
});

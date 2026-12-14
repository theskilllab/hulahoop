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
import Settings from "./Settings";

const workspace = { id: "w1", name: "Northwind", slug: "northwind", defaultPrefix: "NW", lumiHarness: "pi", lumiModel: "m1", timeZone: null };

function renderSettings() {
  render(<Settings workspace={workspace} initialTab="personal" workspaceTab={false} onChanged={async () => undefined} onClose={() => undefined} />);
}

beforeAll(() => {
  HTMLDialogElement.prototype.showModal = function showModal(this: HTMLDialogElement) {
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

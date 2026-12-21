/**
 * PhoneSettings with `tablet`, as App draws it on an iPad (plan D7): a
 * screen, `section.screen` under a page header titled Settings, with the
 * personal blocks only: the GitHub account, API tokens, Lumi's notes, the
 * themes, Sounds and Account. No Workspace group, no Workspace sheet, no
 * closing note, and not a dialog.
 */
import { render, screen, waitFor } from "@testing-library/react";
import type { ComponentProps, ComponentType } from "react";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({
  loadGithubAccount: vi.fn(),
  setGithubToken: vi.fn(),
  clearGithubToken: vi.fn(),
  loadMe: vi.fn(),
  loadApiTokens: vi.fn(),
  createApiToken: vi.fn(),
  revokeApiToken: vi.fn(),
  savedRemote: vi.fn(),
}));
vi.mock("../api", async (importOriginal) => ({ ...(await importOriginal<object>()), ...api }));
const notesApi = vi.hoisted(() => ({ loadMyNotes: vi.fn(), forgetNote: vi.fn() }));
vi.mock("../notesApi", () => notesApi);

import type { Workspace } from "../api";
import PhoneSettingsPanel from "./PhoneSettings";

// `tablet` is not in the component's type yet; the contract is checked at run time.
const PhoneSettings = PhoneSettingsPanel as unknown as ComponentType<ComponentProps<typeof PhoneSettingsPanel> & { tablet?: boolean }>;

const workspace: Workspace = { id: "w1", name: "Northwind", slug: "northwind", defaultPrefix: "NW", lumiHarness: "pi", lumiModel: "m1", timeZone: null };

function renderTablet() {
  const onSignOut = vi.fn();
  const view = render(<PhoneSettings tablet workspace={workspace} onChanged={async () => undefined} onSignOut={onSignOut} />);
  return { onSignOut, ...view };
}

beforeAll(() => {
  HTMLDialogElement.prototype.show = function show(this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
  HTMLDialogElement.prototype.close = function close(this: HTMLDialogElement) {
    this.removeAttribute("open");
  };
});

beforeEach(() => {
  localStorage.clear();
  api.loadGithubAccount.mockResolvedValue(null);
  api.loadApiTokens.mockResolvedValue([]);
  api.loadMe.mockResolvedValue({ name: "Reza" });
  api.savedRemote.mockReturnValue({ url: "https://hulahoop.example", token: "t" });
  notesApi.loadMyNotes.mockResolvedValue([]);
});

describe("Settings on a tablet", () => {
  it("is a screen under a page header titled Settings, not a dialog", () => {
    const { container } = renderTablet();
    const section = container.querySelector("section.screen");
    expect(section).toBeTruthy();
    expect(section?.querySelector(".page-head h1")?.getAttribute("aria-label")).toBe("Settings");
    expect(container.querySelector("dialog")).toBeNull();
  });

  it("holds the GitHub account, API tokens, Lumi's notes, the themes, Sounds and Account", async () => {
    renderTablet();
    await waitFor(() => expect(api.loadGithubAccount).toHaveBeenCalled());
    await waitFor(() => expect(api.loadApiTokens).toHaveBeenCalled());
    expect(screen.getByText("API tokens")).toBeTruthy();
    for (const name of ["What Lumi remembers about you", "Appearance", "Sounds", "Account"]) {
      expect(await screen.findByRole("heading", { name })).toBeTruthy();
    }
    expect(screen.getByRole("radiogroup", { name: "Theme" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Sign out" })).toBeTruthy();
  });

  it("has no Workspace group, no Workspace sheet and no closing note", async () => {
    renderTablet();
    await screen.findByRole("heading", { name: "Sounds" });
    expect(screen.queryByRole("heading", { name: "Workspace" })).toBeNull();
    expect(screen.queryByText("Northwind")).toBeNull();
    expect(screen.queryByRole("dialog", { name: "Workspace settings" })).toBeNull();
    expect(screen.queryByText("Connectors and the workflow are on iPad and your Mac.")).toBeNull();
  });
});

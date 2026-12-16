/**
 * Settings on a phone are their own screen, PhoneSettings: grouped lists of
 * Lumi's notes, the themes, Sounds, Workspace and Account, with no "Done" and
 * nothing that waits for a Save outside the Workspace sheet. The Mac width
 * keeps the Settings dialog with all five Personal blocks.
 */
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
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
// The real module underneath, so `invoke` reaches the shell bridge a Sounds case installs.
vi.mock("../api", async (importOriginal) => ({ ...(await importOriginal<object>()), ...api }));
vi.mock("../routineApi", () => ({ setWorkspaceTimeZone: vi.fn() }));
const notesApi = vi.hoisted(() => ({ loadMyNotes: vi.fn(), forgetNote: vi.fn() }));
vi.mock("../notesApi", () => notesApi);

import { atPhoneWidth, resetWidth } from "../test/device";
import { loadShell } from "../shell";
import type { Workspace } from "../api";
import { savedPalette, THEME_GROUPS, THEMES } from "../theme";
import PhoneSettings from "./PhoneSettings";
import Settings from "./Settings";

const workspace: Workspace = { id: "w1", name: "Northwind", slug: "northwind", defaultPrefix: "NW", lumiHarness: "pi", lumiModel: "m1", timeZone: null };

function renderSettings() {
  render(<Settings workspace={workspace} initialTab="personal" workspaceTab={false} onChanged={async () => undefined} onClose={() => undefined} />);
}

function renderPhone(overrides: Partial<Workspace> = {}) {
  const onChanged = vi.fn(async () => undefined);
  const onSignOut = vi.fn();
  const view = render(<PhoneSettings workspace={{ ...workspace, ...overrides }} onChanged={onChanged} onSignOut={onSignOut} />);
  return { onChanged, onSignOut, ...view };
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

const shellWindow = window as unknown as { __TAURI_INTERNALS__?: { invoke: ReturnType<typeof vi.fn> } };

/** A shell whose `shell_info` says `kind`, as the app sees it once `loadShell` has asked. */
async function inShell(kind: "desktop" | "mobile") {
  const invoke = vi.fn<(command: string, args?: unknown) => Promise<unknown>>((command) => {
    if (command === "shell_info") return Promise.resolve({ kind });
    return kind === "desktop" ? Promise.resolve(null) : Promise.reject(new Error(command));
  });
  shellWindow.__TAURI_INTERNALS__ = { invoke };
  await loadShell();
  return invoke;
}

/** The themes in the order the screen lists them: group by group. */
const ORDERED_THEMES = THEME_GROUPS.flatMap((group) => THEMES.filter((theme) => theme.group === group));

/** The screen's own content, without the Workspace sheet. */
const settingsDialog = () => screen.getByRole("dialog", { name: "Settings" });
const workspaceSheet = () => screen.queryByRole("dialog", { name: "Workspace settings" });

describe("Settings on a phone", () => {
  beforeEach(() => {
    localStorage.clear();
    atPhoneWidth();
  });

  it("shows groups headed Lumi's notes, Appearance, the theme families, Sounds and Workspace", async () => {
    renderPhone();
    for (const name of ["What Lumi remembers about you", "Appearance", "Rosé Pine", "Catppuccin", "Sounds", "Workspace"]) {
      expect(await screen.findByRole("heading", { name })).toBeTruthy();
    }
    expect(screen.queryByRole("heading", { name: "Default" })).toBeNull();
    expect(screen.getByText("Connectors and the workflow are on iPad and your Mac.")).toBeTruthy();
  });

  it("lists every theme as a radio row in one Theme group, the saved one checked, and no theme cards", () => {
    renderPhone();
    const group = screen.getByRole("radiogroup", { name: "Theme" });
    const radios = within(group).getAllByRole("radio");
    expect(radios).toHaveLength(THEMES.length);
    radios.forEach((radio, index) => {
      expect(radio.classList.contains("group-row")).toBe(true);
      expect(radio.textContent).toContain(ORDERED_THEMES[index].name);
      expect(radio.getAttribute("aria-checked")).toBe(ORDERED_THEMES[index].id === savedPalette() ? "true" : "false");
    });
    expect(document.querySelector(".th-card")).toBeNull();
  });

  it("gives each theme row the prototype's sub-line", () => {
    renderPhone();
    const radios = within(screen.getByRole("radiogroup", { name: "Theme" })).getAllByRole("radio");
    const subs = { auto: "Follows your device", dark: "Dark", light: "Light" };
    radios.forEach((radio, index) => {
      expect(radio.querySelector(".group-row-sub")?.textContent).toBe(subs[ORDERED_THEMES[index].kind]);
    });
    expect(screen.queryByText(/Saved on this/)).toBeNull();
  });

  it("has no Done button and no footer", () => {
    renderPhone();
    expect(screen.queryByRole("button", { name: "Done" })).toBeNull();
    expect(document.querySelector(".settings-actions")).toBeNull();
  });

  it("applies and stores a theme on a press of its row", async () => {
    renderPhone();
    const index = ORDERED_THEMES.findIndex((theme) => theme.id !== savedPalette() && !theme.id.startsWith("default"));
    const chosen = ORDERED_THEMES[index];
    const radio = () => within(screen.getByRole("radiogroup", { name: "Theme" })).getAllByRole("radio")[index];
    await userEvent.click(radio());
    expect(radio().getAttribute("aria-checked")).toBe("true");
    expect(savedPalette()).toBe(chosen.id);
    expect(document.documentElement.dataset.palette).toBe(chosen.id);
    expect(within(screen.getByRole("radiogroup", { name: "Theme" })).getAllByRole("radio").filter((row) => row.getAttribute("aria-checked") === "true")).toHaveLength(1);
  });

  it("shows neither the GitHub account nor API tokens, and never loads them", () => {
    renderPhone();
    expect(screen.queryByText("GitHub account")).toBeNull();
    expect(screen.queryByText("API tokens")).toBeNull();
    expect(screen.queryByLabelText("Personal access token")).toBeNull();
    expect(api.loadGithubAccount).not.toHaveBeenCalled();
    expect(api.loadApiTokens).not.toHaveBeenCalled();
  });

  it("opens without a modal, so the tab bar stays over it", () => {
    const showModal = vi.spyOn(HTMLDialogElement.prototype, "showModal");
    const show = vi.spyOn(HTMLDialogElement.prototype, "show");
    renderPhone();
    expect(showModal).not.toHaveBeenCalled();
    expect(show).toHaveBeenCalled();
    const dialog = document.querySelector(".settings-dialog.phone-settings");
    expect(dialog?.hasAttribute("open")).toBe(true);
    expect(dialog?.querySelector("#settings-title")?.textContent).toBe("Settings");
    expect(dialog?.querySelector(".settings-content")).toBeTruthy();
    showModal.mockRestore();
    show.mockRestore();
  });

  it("waits for no Save: no field, select, checkbox or Save button outside the Workspace sheet", () => {
    renderPhone();
    const dialog = settingsDialog();
    expect(within(dialog).queryAllByRole("textbox")).toEqual([]);
    expect(within(dialog).queryAllByRole("combobox")).toEqual([]);
    expect(within(dialog).queryAllByRole("checkbox")).toEqual([]);
    expect(within(dialog).queryByRole("button", { name: "Save" })).toBeNull();
    expect(workspaceSheet()).toBeNull();
  });
});

describe("Sounds on a phone", () => {
  beforeEach(() => {
    localStorage.clear();
    atPhoneWidth();
  });
  afterEach(() => {
    delete shellWindow.__TAURI_INTERNALS__;
  });

  it("with no shell: the Play sounds switch, its sub-line, and no Try buttons", () => {
    renderPhone();
    expect(screen.getByRole("switch", { name: "Play sounds" })).toBeTruthy();
    expect(screen.getByText("We notify you when tasks reach your Inbox or when they are done.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Try inbox sound" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Try done sound" })).toBeNull();
  });

  it("under the mobile shell: the switch, and no Try buttons", async () => {
    await inShell("mobile");
    renderPhone();
    expect(screen.getByRole("switch", { name: "Play sounds" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Try inbox sound" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Try done sound" })).toBeNull();
  });

  it("under the desktop shell: the switch and both Try buttons, each playing its sound", async () => {
    const invoke = await inShell("desktop");
    renderPhone();
    expect(screen.getByRole("switch", { name: "Play sounds" })).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Try inbox sound" }));
    await userEvent.click(screen.getByRole("button", { name: "Try done sound" }));
    const played = invoke.mock.calls.filter(([command]) => command === "play_sound").map(([, args]) => args);
    expect(played).toEqual([{ sound: "inbox" }, { sound: "done" }]);
  });

  it("the switch stores off, and turning it back on stores on and plays the Inbox sound", async () => {
    const invoke = await inShell("desktop");
    renderPhone();
    const toggle = () => screen.getByRole("switch", { name: "Play sounds" });
    expect(toggle().getAttribute("aria-checked")).toBe("true");
    await userEvent.click(toggle());
    expect(toggle().getAttribute("aria-checked")).toBe("false");
    expect(localStorage.getItem("hulahoop.sounds")).toBe("off");
    await userEvent.click(toggle());
    expect(localStorage.getItem("hulahoop.sounds")).toBe("on");
    const played = invoke.mock.calls.filter(([command]) => command === "play_sound").map(([, args]) => args);
    expect(played).toEqual([{ sound: "inbox" }]);
  });
});

describe("the Workspace row and sheet on a phone", () => {
  beforeEach(() => {
    localStorage.clear();
    atPhoneWidth();
    api.updateWorkspace.mockReset();
    api.setWorkspaceLumi.mockReset();
    api.loadMe.mockResolvedValue({ id: "u1", name: "Reza", email: null, role: "owner" });
    api.loadMembers.mockResolvedValue([]);
    api.loadRegistration.mockResolvedValue("invite");
  });

  const row = () => screen.getByRole("button", { name: /^Northwind/ });

  it("shows the name over the prefix and Lumi's model, leaving out a missing time zone", () => {
    renderPhone();
    expect(row().querySelector(".group-row-sub")?.textContent).toBe("Prefix NW · Lumi uses m1");
  });

  it("shows the time zone when there is one, and leaves out a missing model", () => {
    renderPhone({ lumiModel: null, timeZone: "Europe/Amsterdam" });
    expect(row().querySelector(".group-row-sub")?.textContent).toBe("Prefix NW · Europe/Amsterdam");
  });

  it("opens a Workspace settings sheet with Cancel and Save, and no Done", async () => {
    renderPhone();
    expect(workspaceSheet()).toBeNull();
    await userEvent.click(row());
    const sheet = workspaceSheet()!;
    expect(sheet).toBeTruthy();
    expect(within(sheet).getByLabelText("Workspace name")).toBeTruthy();
    expect(within(sheet).getByRole("button", { name: "Cancel" })).toBeTruthy();
    expect(within(sheet).getByRole("button", { name: "Save" })).toBeTruthy();
    expect(within(sheet).queryByRole("button", { name: "Done" })).toBeNull();
  });

  it("saves from the sheet: updateWorkspace, then onChanged, then the sheet closes", async () => {
    api.updateWorkspace.mockResolvedValue(undefined);
    const { onChanged } = renderPhone();
    await userEvent.click(row());
    const name = within(workspaceSheet()!).getByLabelText("Workspace name");
    await userEvent.clear(name);
    await userEvent.type(name, "Northwind Co");
    await userEvent.click(within(workspaceSheet()!).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(workspaceSheet()).toBeNull());
    expect(api.updateWorkspace).toHaveBeenCalledWith("w1", "Northwind Co", "NW");
    expect(onChanged).toHaveBeenCalled();
    expect(api.setWorkspaceLumi).not.toHaveBeenCalled();
  });

  it("discards from Cancel: nothing is saved and the fields start over when it opens again", async () => {
    const { onChanged } = renderPhone();
    await userEvent.click(row());
    const name = within(workspaceSheet()!).getByLabelText("Workspace name");
    await userEvent.clear(name);
    await userEvent.type(name, "Something else");
    await userEvent.click(within(workspaceSheet()!).getByRole("button", { name: "Cancel" }));
    expect(workspaceSheet()).toBeNull();
    expect(api.updateWorkspace).not.toHaveBeenCalled();
    expect(api.setWorkspaceLumi).not.toHaveBeenCalled();
    expect(onChanged).not.toHaveBeenCalled();
    await userEvent.click(row());
    expect((within(workspaceSheet()!).getByLabelText("Workspace name") as HTMLInputElement).value).toBe("Northwind");
  });

  it("does not close while saving", async () => {
    api.updateWorkspace.mockReturnValue(new Promise(() => undefined));
    renderPhone();
    await userEvent.click(row());
    const name = within(workspaceSheet()!).getByLabelText("Workspace name");
    await userEvent.type(name, " Co");
    await userEvent.click(within(workspaceSheet()!).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(api.updateWorkspace).toHaveBeenCalled());
    await userEvent.click(within(workspaceSheet()!).getByRole("button", { name: "Cancel" }));
    expect(workspaceSheet()).toBeTruthy();
  });

  it("shows a failed save in the sheet and keeps it open", async () => {
    api.updateWorkspace.mockRejectedValue(new Error("prefix taken"));
    renderPhone();
    await userEvent.click(row());
    const name = within(workspaceSheet()!).getByLabelText("Workspace name");
    await userEvent.type(name, " Co");
    await userEvent.click(within(workspaceSheet()!).getByRole("button", { name: "Save" }));
    const alert = await within(workspaceSheet()!).findByRole("alert");
    expect(alert.textContent).toContain("prefix taken");
    expect(workspaceSheet()).toBeTruthy();
  });
});

describe("the Account group on a phone", () => {
  beforeEach(() => {
    localStorage.clear();
    atPhoneWidth();
    api.loadMe.mockReset();
  });

  it("is absent without a saved server, and does not ask who is signed in", () => {
    api.savedRemote.mockReturnValue(null);
    renderPhone();
    expect(screen.queryByRole("heading", { name: "Account" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Sign out" })).toBeNull();
    expect(api.loadMe).not.toHaveBeenCalled();
  });

  it("shows who is signed in to which server, and Sign out calls its handler", async () => {
    api.savedRemote.mockReturnValue({ url: "https://hoop.example.com", token: "t" });
    api.loadMe.mockResolvedValue({ id: "u1", name: "Reza", email: null, role: "owner" });
    const { onSignOut } = renderPhone();
    const group = (await screen.findByRole("heading", { name: "Account" })).closest("section")!;
    expect(await within(group).findByText("Reza")).toBeTruthy();
    expect(within(group).getByText("hoop.example.com")).toBeTruthy();
    await userEvent.click(within(group).getByRole("button", { name: "Sign out" }));
    expect(onSignOut).toHaveBeenCalledTimes(1);
  });

  it("shows the host alone when asking who is signed in fails", async () => {
    api.savedRemote.mockReturnValue({ url: "https://hoop.example.com", token: "t" });
    api.loadMe.mockRejectedValue(new Error("offline"));
    renderPhone();
    const group = (await screen.findByRole("heading", { name: "Account" })).closest("section")!;
    await waitFor(() => expect(api.loadMe).toHaveBeenCalled());
    expect(within(group).getByText("hoop.example.com")).toBeTruthy();
    expect(within(group).queryByText("Reza")).toBeNull();
    expect(within(group).getByRole("button", { name: "Sign out" })).toBeTruthy();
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

describe("Settings' theme text with no shell", () => {
  it("names the Mac", async () => {
    renderSettings();
    expect(await screen.findByText("Switches between Default Light and Default Dark with your Mac.")).toBeTruthy();
    expect(screen.getByText(/Saved on this Mac\./)).toBeTruthy();
  });
});

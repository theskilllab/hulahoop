import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({
  loadGithubAccount: vi.fn(),
  setGithubToken: vi.fn(),
  clearGithubToken: vi.fn(),
  loadModels: vi.fn(),
  setWorkspaceLumi: vi.fn(),
  updateWorkspace: vi.fn(),
  // What Members and ApiTokens load, so the whole sheet renders.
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
  // A signed-in remote: if a Sign out block were still in Personal, it would show.
  savedRemote: vi.fn(),
  signOut: vi.fn(),
}));

vi.mock("../api", () => api);
const routineApi = vi.hoisted(() => ({ setWorkspaceTimeZone: vi.fn() }));
vi.mock("../routineApi", () => routineApi);
const notesApi = vi.hoisted(() => ({ loadMyNotes: vi.fn(), forgetNote: vi.fn() }));
vi.mock("../notesApi", () => notesApi);

import css from "../styles.css?raw";
import Settings, { GithubAccountBlock } from "./Settings";

const account = {
  login: "rez",
  name: "Rez Muh",
  avatarUrl: null,
  tokenHint: "github_pat_…a1B2",
  validatedAt: new Date().toISOString(),
  problems: [] as string[],
};

beforeEach(() => {
  api.loadGithubAccount.mockResolvedValue(null);
});

describe("GithubAccountBlock", () => {
  it("asks for a token when there is none, and explains the permissions", async () => {
    render(<GithubAccountBlock />);
    const input = (await screen.findByLabelText("Personal access token")) as HTMLInputElement;
    expect(input.type).toBe("password");
    expect((screen.getByRole("button", { name: "Save" }) as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByText(/Pull requests \(read and write\)/)).toBeTruthy();
  });

  it("saves a token and shows the account it belongs to", async () => {
    api.setGithubToken.mockResolvedValue(account);
    render(<GithubAccountBlock />);
    await userEvent.type(await screen.findByLabelText("Personal access token"), "github_pat_secret{Enter}");
    expect(api.setGithubToken).toHaveBeenCalledWith("github_pat_secret");
    expect(await screen.findByText("Rez Muh")).toBeTruthy();
    expect(screen.getByText("github_pat_…a1B2")).toBeTruthy();
    expect(screen.queryByLabelText("Personal access token")).toBeNull();
  });

  it("shows why GitHub refused a token", async () => {
    api.setGithubToken.mockRejectedValue(new Error("GitHub refused the token: Bad credentials"));
    render(<GithubAccountBlock />);
    await userEvent.type(await screen.findByLabelText("Personal access token"), "nope");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect((await screen.findByRole("alert")).textContent).toBe("GitHub refused the token: Bad credentials");
    expect(screen.getByLabelText("Personal access token")).toBeTruthy();
  });

  it("lists what the token cannot do, and replaces or removes it", async () => {
    api.loadGithubAccount.mockResolvedValue({ ...account, problems: ["Cannot read checks on northwind/relay-api"] });
    api.clearGithubToken.mockResolvedValue(true);
    render(<GithubAccountBlock />);
    expect(await screen.findByText("Cannot read checks on northwind/relay-api")).toBeTruthy();

    await userEvent.click(screen.getByRole("button", { name: "Replace" }));
    expect(screen.getByLabelText("Personal access token")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByLabelText("Personal access token")).toBeNull();

    // Remove asks first; Keep leaves the token alone.
    await userEvent.click(screen.getByRole("button", { name: "Remove" }));
    expect(api.clearGithubToken).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Keep" }));
    expect(screen.getByText("Rez Muh")).toBeTruthy();

    await userEvent.click(screen.getByRole("button", { name: "Remove" }));
    await userEvent.click(screen.getByRole("button", { name: "Remove token" }));
    expect(api.clearGithubToken).toHaveBeenCalledTimes(1);
    expect(await screen.findByLabelText("Personal access token")).toBeTruthy();
  });

  it("shows a failed check as an error with Retry, never as no token", async () => {
    api.loadGithubAccount.mockRejectedValueOnce(new Error("server unreachable"));
    api.loadGithubAccount.mockResolvedValueOnce(account);
    render(<GithubAccountBlock />);
    expect((await screen.findByRole("alert")).textContent).toBe("Could not check your GitHub account: server unreachable");
    expect(screen.queryByLabelText("Personal access token")).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("Rez Muh")).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
  });
});

const workspace = {
  id: "w1",
  name: "Northwind",
  slug: "northwind",
  defaultPrefix: "NW",
  lumiHarness: "pi",
  lumiModel: "m1",
  timeZone: null as string | null,
};

function renderSettings(initialTab: "personal" | "workspace") {
  return render(
    <Settings workspace={workspace} initialTab={initialTab} onChanged={async () => undefined} onClose={() => undefined} />,
  );
}

describe("Settings", () => {
  beforeAll(() => {
    HTMLDialogElement.prototype.showModal = function showModal(this: HTMLDialogElement) {
      this.setAttribute("open", "");
    };
    HTMLDialogElement.prototype.close = function close(this: HTMLDialogElement) {
      this.removeAttribute("open");
    };
  });

  beforeEach(() => {
    api.loadModels.mockResolvedValue([{ id: "m1", label: "Model one" }]);
    api.loadMe.mockResolvedValue({ id: "u1", userId: "u1", name: "Ada", email: "ada@example.com", role: "owner" });
    api.loadMembers.mockResolvedValue([
      { userId: "u1", name: "Ada", email: "ada@example.com", role: "owner" },
      { userId: "u2", name: "Grace", email: "grace@example.com", role: "member" },
    ]);
    api.loadRegistration.mockResolvedValue("closed");
    api.loadApiTokens.mockResolvedValue([]);
    api.savedRemote.mockReturnValue({ url: "https://hulahoop.example", label: "hulahoop.example" });
    api.signOut.mockResolvedValue(undefined);
    notesApi.loadMyNotes.mockResolvedValue([]);
  });

  it("shows what Lumi remembers on the Personal tab, after API tokens and before Theme", async () => {
    renderSettings("personal");
    const notes = await screen.findByText("What Lumi remembers about you");
    const tokens = screen.getByText("API tokens");
    const theme = screen.getByText("Theme", { selector: ".field-label" });
    const follows = (a: Node, b: Node) => Boolean(a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING);
    expect(follows(tokens, notes)).toBe(true);
    expect(follows(notes, theme)).toBe(true);
    expect(notesApi.loadMyNotes).toHaveBeenCalledWith("w1");
  });

  it("has exactly two tabs, Personal and Workspace", () => {
    renderSettings("personal");
    const tabs = screen.getAllByRole("tab").map((tab) => tab.textContent);
    expect(tabs).toEqual(["Personal", "Workspace"]);
    expect(screen.queryByRole("tab", { name: "Members" })).toBeNull();
  });

  it("moves between the two tabs with the arrow keys, Home and End", async () => {
    renderSettings("personal");
    const personal = screen.getByRole("tab", { name: "Personal" });
    const workspaceTab = screen.getByRole("tab", { name: "Workspace" });
    personal.focus();
    await userEvent.keyboard("{ArrowRight}");
    expect(workspaceTab.getAttribute("aria-selected")).toBe("true");
    await userEvent.keyboard("{ArrowRight}");
    expect(personal.getAttribute("aria-selected")).toBe("true");
    await userEvent.keyboard("{End}");
    expect(workspaceTab.getAttribute("aria-selected")).toBe("true");
    await userEvent.keyboard("{Home}");
    expect(personal.getAttribute("aria-selected")).toBe("true");
  });

  it("orders the Workspace tab: Workspace name, Members, Registration, Lumi", async () => {
    renderSettings("workspace");
    const name = screen.getByLabelText("Workspace name");
    const members = await screen.findByRole("list", { name: "Members" });
    const registration = screen.getByRole("radiogroup", { name: "Registration" });
    const lumi = screen.getByText("Lumi", { selector: ".field-label" });
    const follows = (a: Node, b: Node) =>
      Boolean(a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING);
    expect(follows(name, members)).toBe(true);
    expect(follows(members, registration)).toBe(true);
    expect(follows(registration, lumi)).toBe(true);
    // The old "Workspace" heading is gone; the field carries the name.
    expect(screen.queryByText("Workspace", { selector: "strong" })).toBeNull();
  });

  it("puts Lumi's hint under its Harness and Model dropdowns", () => {
    renderSettings("workspace");
    const hint = screen.getByText(/Choose the harness and model for Ask Lumi/);
    const harness = screen.getByLabelText("Harness");
    expect(Boolean(harness.compareDocumentPosition(hint) & Node.DOCUMENT_POSITION_FOLLOWING)).toBe(true);
  });

  it("shows Play sounds on the Personal tab, after Theme, and not on the Workspace tab", async () => {
    renderSettings("personal");
    const theme = await screen.findByText("Theme", { selector: ".field-label" });
    const sounds = screen.getByRole("checkbox", { name: "Play sounds" });
    expect(Boolean(theme.compareDocumentPosition(sounds) & Node.DOCUMENT_POSITION_FOLLOWING)).toBe(true);
    await userEvent.click(screen.getByRole("tab", { name: "Workspace" }));
    expect(screen.queryByRole("checkbox", { name: "Play sounds" })).toBeNull();
  });

  it("has no Session or Sign out block on the Personal tab, even when signed in", async () => {
    renderSettings("personal");
    await screen.findByText("Theme", { selector: ".field-label" });
    expect(screen.queryByRole("button", { name: "Sign out" })).toBeNull();
    expect(screen.queryByText("Session")).toBeNull();
  });

  // Contract: the plan's D9 — on a phone or tablet the Workspace tab is not
  // rendered, and the sheet stays on Personal even when asked for Workspace.
  describe("without the Workspace tab", () => {
    const renderWithout = (initialTab: "personal" | "workspace") =>
      render(
        <Settings
          workspace={workspace}
          initialTab={initialTab}
          workspaceTab={false}
          onChanged={async () => undefined}
          onClose={() => undefined}
        />,
      );

    it("has no tab named Workspace and no Workspace field", async () => {
      renderWithout("personal");
      await screen.findByText("Theme", { selector: ".field-label" });
      expect(screen.queryByRole("tab", { name: "Workspace" })).toBeNull();
      expect(screen.queryByRole("tablist")).toBeNull();
      expect(screen.queryByLabelText("Workspace name")).toBeNull();
      expect(screen.queryByRole("list", { name: "Members" })).toBeNull();
    });

    it("opens on Personal when asked for Workspace", async () => {
      renderWithout("workspace");
      expect(await screen.findByText("Theme", { selector: ".field-label" })).toBeTruthy();
      expect(screen.queryByLabelText("Workspace name")).toBeNull();
      expect(screen.queryByRole("radiogroup", { name: "Registration" })).toBeNull();
    });
  });

  it("keeps both tabs when `workspaceTab` is left out", () => {
    renderSettings("personal");
    expect(screen.getAllByRole("tab").map((tab) => tab.textContent)).toEqual(["Personal", "Workspace"]);
  });
});

/** The declarations of every rule whose selector list is exactly `selector`. */
function rulesFor(selector: string): string[] {
  const found: string[] = [];
  const plain = css.replace(/\/\*[\s\S]*?\*\//g, "");
  for (const match of plain.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    if (match[1].trim() === selector) found.push(match[2]);
  }
  return found;
}

describe("Settings styles", () => {
  it("draws the sheet's sections flat, without card borders", () => {
    const block = rulesFor(".settings-content .settings-block").join(";");
    expect(block).toMatch(/border:\s*0/);
    expect(block).toMatch(/padding:\s*0/);
  });

  it("lays out every run option's title over its description, not only the theme cards'", () => {
    expect(rulesFor(".run-opt .stack").join(";")).toMatch(/display:\s*grid/);
    expect(css).not.toContain(".th-card .stack");
  });
});

describe("GithubAccountBlock layout", () => {
  it("shows the account as a member row: name, @login, key hint and checked, each in its own element", async () => {
    api.loadGithubAccount.mockResolvedValue(account);
    const { container } = render(<GithubAccountBlock />);
    await screen.findByText("Rez Muh");
    const row = container.querySelector(".mem-list .mem");
    expect(row).not.toBeNull();
    const own = (text: string | RegExp) =>
      Array.from(row!.querySelectorAll("*")).filter((el) =>
        el.children.length === 0 && (typeof text === "string" ? el.textContent === text : text.test(el.textContent ?? "")),
      );
    expect(own("Rez Muh")).toHaveLength(1);
    expect(own("@rez")).toHaveLength(1);
    expect(own("github_pat_…a1B2")).toHaveLength(1);
    expect(own(/^checked /)).toHaveLength(1);
    expect(row!.textContent).not.toContain("·");
    expect(row!.querySelector(".mem-who .mem-sub")?.textContent).toBe("@rez");
    expect(row!.querySelector(".mem-ro")?.textContent).toMatch(/^checked /);
  });

  it("asks for the token in a row with no heading-style label of its own", async () => {
    const { container } = render(<GithubAccountBlock />);
    const input = (await screen.findByLabelText("Personal access token")) as HTMLInputElement;
    expect(input.type).toBe("password");
    expect(input.closest("form")?.classList.contains("mem-inv")).toBe(true);
    const labels = Array.from(container.querySelectorAll(".field-label")).map((el) => el.textContent);
    expect(labels).toEqual(["GitHub account"]);
  });
});

describe("the workspace's time zone", () => {
  const realResolved = Intl.DateTimeFormat.prototype.resolvedOptions;

  /** Makes the computer's own zone `zone`, as `Intl.DateTimeFormat().resolvedOptions()` reports it. */
  function computerIn(zone: string) {
    vi.spyOn(Intl.DateTimeFormat.prototype, "resolvedOptions").mockImplementation(function resolvedOptions(
      this: Intl.DateTimeFormat,
    ) {
      return { ...realResolved.call(this), timeZone: zone };
    });
  }

  function renderWith(timeZone: string | null) {
    const onClose = vi.fn();
    render(
      <Settings
        workspace={{ ...workspace, timeZone }}
        initialTab="workspace"
        onChanged={async () => undefined}
        onClose={onClose}
      />,
    );
    return { onClose };
  }

  const select = () => screen.getByLabelText("Time zone") as HTMLSelectElement;
  const optionLabels = () => [...select().options].map((option) => option.textContent);

  beforeAll(() => {
    HTMLDialogElement.prototype.showModal = function showModal(this: HTMLDialogElement) {
      this.setAttribute("open", "");
    };
    HTMLDialogElement.prototype.close = function close(this: HTMLDialogElement) {
      this.removeAttribute("open");
    };
  });

  beforeEach(() => {
    api.loadModels.mockResolvedValue([{ id: "m1", label: "Model one" }]);
    api.loadMe.mockResolvedValue({ id: "u1", userId: "u1", name: "Ada", email: "ada@example.com", role: "owner" });
    api.loadMembers.mockResolvedValue([]);
    api.loadRegistration.mockResolvedValue("closed");
    api.loadApiTokens.mockResolvedValue([]);
    api.savedRemote.mockReturnValue(null);
    routineApi.setWorkspaceTimeZone.mockReset();
    routineApi.setWorkspaceTimeZone.mockResolvedValue(undefined);
    computerIn("Asia/Jakarta");
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("shows the saved zone", () => {
    renderWith("Asia/Jakarta");
    expect(select().value).toBe("Asia/Jakarta");
  });

  it("lists UTC first, then the browser's zones", () => {
    renderWith("Asia/Jakarta");
    const labels = optionLabels();
    expect(labels[0]).toBe("UTC");
    expect(labels).toContain("Europe/Berlin");
    expect(labels.filter((label) => label === "UTC")).toHaveLength(1);
  });

  it("still shows a saved zone this browser does not list, and keeps it on Save", async () => {
    vi.spyOn(Intl, "supportedValuesOf").mockReturnValue(["Asia/Jakarta", "Europe/Berlin"]);
    const { onClose } = renderWith("America/Coyhaique");
    expect(select().value).toBe("America/Coyhaique");
    expect(optionLabels().filter((label) => label === "America/Coyhaique")).toHaveLength(1);
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    await vi.waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(routineApi.setWorkspaceTimeZone).not.toHaveBeenCalled();
  });

  it("shows UTC (not set) while no zone is saved", () => {
    renderWith(null);
    expect(select().selectedOptions[0]?.textContent).toBe("UTC (not set)");
    expect(optionLabels()[0]).toBe("UTC (not set)");
  });

  it("offers no unset choice once a zone is saved", () => {
    renderWith("Asia/Jakarta");
    expect(optionLabels()).not.toContain("UTC (not set)");
  });

  it("comes after the Lumi block on the Workspace tab", () => {
    renderWith(null);
    const lumi = screen.getByText("Lumi", { selector: ".field-label" });
    expect(Boolean(lumi.compareDocumentPosition(select()) & Node.DOCUMENT_POSITION_FOLLOWING)).toBe(true);
  });

  it("saves a chosen zone with the section's Save", async () => {
    renderWith("Asia/Jakarta");
    await userEvent.selectOptions(select(), "Europe/Berlin");
    expect(routineApi.setWorkspaceTimeZone).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(routineApi.setWorkspaceTimeZone).toHaveBeenCalledWith("w1", "Europe/Berlin");
  });

  it("makes no call when the zone did not change", async () => {
    const { onClose } = renderWith("Asia/Jakarta");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    await vi.waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(routineApi.setWorkspaceTimeZone).not.toHaveBeenCalled();
  });

  it("never saves the unset choice", async () => {
    const { onClose } = renderWith(null);
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    await vi.waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(routineApi.setWorkspaceTimeZone).not.toHaveBeenCalled();
  });

  it("picks the computer's zone, then stops offering it", async () => {
    computerIn("Europe/Lisbon");
    renderWith("Asia/Jakarta");
    await userEvent.click(screen.getByRole("button", { name: "Use this computer's (Europe/Lisbon)" }));
    expect(select().value).toBe("Europe/Lisbon");
    expect(screen.queryByRole("button", { name: /Use this computer's/ })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(routineApi.setWorkspaceTimeZone).toHaveBeenCalledWith("w1", "Europe/Lisbon");
  });

  it("does not offer the computer's zone when it is the one chosen", () => {
    computerIn("Asia/Jakarta");
    renderWith("Asia/Jakarta");
    expect(screen.queryByRole("button", { name: /Use this computer's/ })).toBeNull();
  });

  it("offers the computer's zone while none is saved", () => {
    computerIn("Asia/Jakarta");
    renderWith(null);
    expect(screen.getByRole("button", { name: "Use this computer's (Asia/Jakarta)" })).toBeTruthy();
  });

  it("shows a refusal as the section's error", async () => {
    routineApi.setWorkspaceTimeZone.mockRejectedValue(new Error("Only an owner can change the time zone"));
    renderWith("Asia/Jakarta");
    await userEvent.selectOptions(select(), "Europe/Berlin");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    const alert = await screen.findByRole("alert");
    expect(within(alert).getByText(/Only an owner can change the time zone/)).toBeTruthy();
  });
});

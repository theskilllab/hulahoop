import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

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

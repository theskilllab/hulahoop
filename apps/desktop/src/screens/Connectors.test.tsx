import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { ConnectorRow, GithubInstallation, GithubPermission, SignIn } from "../api";

const api = vi.hoisted(() => ({
  gql: vi.fn(),
  loadConnections: vi.fn(),
  setConnectorPlan: vi.fn(),
  loadDecisionSetup: vi.fn(),
  setDecisionSource: vi.fn(),
  startSignIn: vi.fn(),
  loadSignIn: vi.fn(),
  submitSignInCode: vi.fn(),
  cancelSignIn: vi.fn(),
  loadGithubInstallations: vi.fn(),
}));

vi.mock("../api", () => api);

import { Connectors, SignInDialog } from "./Connectors";

// jsdom has <dialog> but not its modal methods.
beforeAll(() => {
  HTMLDialogElement.prototype.showModal = function showModal(this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
  HTMLDialogElement.prototype.close = function close(this: HTMLDialogElement) {
    this.removeAttribute("open");
  };
});

const row = (over: Partial<ConnectorRow>): ConnectorRow => ({
  id: "claude-sub",
  provider: "claude_code",
  kind: "subscription",
  group: "Agent access",
  name: "Claude subscription",
  icon: "spark",
  desc: "Sign in with your Claude plan.",
  enables: "Claude models in Claude Code and Pi",
  connected: false,
  label: null,
  appId: null,
  connectedAt: null,
  harnesses: ["claude_code", "pi"],
  plans: [],
  plan: null,
  ...over,
});

const entries = (): ConnectorRow[] => [
  row({}),
  row({ id: "claude-api", kind: "api_key", name: "Claude API key", enables: "Claude models in Claude Code and Pi" }),
  row({ id: "codex-sub", provider: "openai_codex", name: "Codex subscription", enables: "OpenAI Codex models in Pi", harnesses: ["pi"] }),
  row({ id: "opencode-go", provider: "opencode_go", kind: "api_key", name: "OpenCode Go key", enables: "OpenCode Go models in Pi", harnesses: ["pi"] }),
];

const signIn = (over: Partial<SignIn> = {}): SignIn => ({
  id: "s1",
  connectorId: "claude-sub",
  state: "waiting",
  url: "https://claude.ai/oauth/authorize?code=true",
  userCode: null,
  needsCode: false,
  error: null,
  ...over,
});

beforeEach(() => {
  api.loadConnections.mockResolvedValue(entries());
  api.loadDecisionSetup.mockRejectedValue(new Error("not asked"));
  api.cancelSignIn.mockResolvedValue(true);
  api.loadSignIn.mockImplementation(() => new Promise(() => {}));
  api.loadGithubInstallations.mockReset();
  api.loadGithubInstallations.mockResolvedValue([]);
});

describe("Connectors", () => {
  it("lists the five agent access entries with what each enables, and how each connects", async () => {
    render(<Connectors />);
    const claude = (await screen.findByText("Claude subscription")).closest(".cn-row") as HTMLElement;
    expect(within(claude).getByText("Claude models in Claude Code and Pi")).toBeTruthy();
    expect(within(claude).getByRole("button", { name: "Sign in to Claude" })).toBeTruthy();
    expect(within(claude).getByRole("button", { name: "Use a setup token" })).toBeTruthy();

    const codex = screen.getByText("Codex subscription").closest(".cn-row") as HTMLElement;
    expect(within(codex).getByText("OpenAI Codex models in Pi")).toBeTruthy();
    expect(within(codex).getByRole("button", { name: "Sign in to Codex" })).toBeTruthy();
    expect(within(codex).queryByRole("button", { name: "Use a setup token" })).toBeNull();

    const go = screen.getByText("OpenCode Go key").closest(".cn-row") as HTMLElement;
    await userEvent.click(within(go).getByRole("button", { name: "Connect" }));
    const dialog = screen.getByRole("dialog", { name: "Connect OpenCode Go key" });
    await userEvent.type(within(dialog).getByLabelText(/^API key/), "go-key");
    api.gql.mockResolvedValue({});
    await userEvent.click(within(dialog).getByRole("button", { name: "Connect" }));
    expect(api.gql).toHaveBeenCalledWith(expect.stringContaining("setAgentKey"), { id: "opencode-go", key: "go-key" });
  });

  it("connects a decision model with an OpenRouter key, then offers its models", async () => {
    const decision = row({
      id: "decision",
      provider: "decision",
      kind: "api_key",
      group: "Decision model",
      name: "Decision model",
      enables: "Turns that end without a verdict line, and sharper failure reasons",
      harnesses: [],
    });
    api.loadConnections.mockResolvedValue([...entries(), decision]);
    const { unmount } = render(<Connectors />);
    const entry = (await screen.findByText("Decision model", { selector: "strong" })).closest(".cn-row") as HTMLElement;
    await userEvent.click(within(entry).getByRole("button", { name: "Connect" }));
    const dialog = screen.getByRole("dialog", { name: "Connect Decision model" });
    await userEvent.type(within(dialog).getByLabelText(/^OpenRouter API key/), "sk-or-v1-abc");
    api.gql.mockResolvedValue({});
    await userEvent.click(within(dialog).getByRole("button", { name: "Check and connect" }));
    expect(api.gql).toHaveBeenCalledWith(expect.stringContaining("setAgentKey"), { id: "decision", key: "sk-or-v1-abc" });
    unmount();

    // Connected: the model is chosen where other entries choose a plan.
    const connectedRow = {
      ...decision,
      connected: true,
      plans: [
        { id: "typesafe/jev-1.14", name: "Jev 1.14 (TypeSafe)" },
        { id: "cloudflare/clef", name: "Clef (Cloudflare)" },
      ],
      plan: null,
    };
    api.loadConnections.mockResolvedValue([connectedRow]);
    api.setConnectorPlan.mockResolvedValue({ ...connectedRow, plan: "cloudflare/clef" });
    render(<Connectors />);
    const connected = (await screen.findByText("Decision model", { selector: "strong" })).closest(".cn-row") as HTMLElement;
    const model = within(connected).getByLabelText("Model") as HTMLSelectElement;
    expect(within(connected).getByRole("option", { name: "Jev 1.14 (default)" })).toBeTruthy();
    await userEvent.selectOptions(model, "cloudflare/clef");
    expect(api.setConnectorPlan).toHaveBeenCalledWith("decision", "cloudflare/clef");
  });

  it("serves the decision model from a connected OpenCode Go key in one click, and lists its models", async () => {
    const decision = row({
      id: "decision",
      provider: "decision",
      kind: "api_key",
      group: "Decision model",
      name: "Decision model",
      harnesses: [],
    });
    const setup = (source: string, active: boolean, model: string | null) => ({
      source,
      active,
      sources: [
        {
          id: "opencode-go",
          name: "OpenCode Go",
          connected: true,
          model,
          models: [
            { id: "jev-1.14", name: "Jev 1.14" },
            { id: "gemini-decision-1", name: "Gemini Decision 1" },
          ],
        },
        { id: "openrouter", name: "OpenRouter", connected: false, model: "typesafe/jev-1.14", models: [] },
      ],
    });
    api.loadConnections.mockResolvedValue([...entries(), decision]);
    api.loadDecisionSetup.mockResolvedValue(setup("openrouter", false, null));
    api.setDecisionSource.mockResolvedValue(setup("opencode-go", true, "jev-1.14"));
    render(<Connectors />);
    const entry = (await screen.findByText("Decision model", { selector: "strong" })).closest(".cn-row") as HTMLElement;

    // Not on until chosen; the pasted key is still on offer.
    expect(within(entry).getByText("Not connected")).toBeTruthy();
    expect(within(entry).getByRole("button", { name: "Use an OpenRouter key" })).toBeTruthy();
    await userEvent.click(await within(entry).findByRole("button", { name: "Use OpenCode Go" }));
    expect(api.setDecisionSource).toHaveBeenCalledWith("opencode-go", null);

    expect(await within(entry).findByText(/Served by your OpenCode Go key/)).toBeTruthy();
    expect(within(entry).getByText("Connected")).toBeTruthy();
    const model = within(entry).getByLabelText("Model") as HTMLSelectElement;
    expect(model.value).toBe("jev-1.14");
    expect([...model.options].map((option) => option.text)).toEqual(["Jev 1.14", "Gemini Decision 1"]);
    await userEvent.selectOptions(model, "gemini-decision-1");
    expect(api.setDecisionSource).toHaveBeenLastCalledWith("opencode-go", "gemini-decision-1");

    // One key stored, so there is nothing to choose between.
    expect(within(entry).queryByLabelText("Served by")).toBeNull();

    // No OpenRouter key to fall back to: stopping is a button.
    api.setDecisionSource.mockResolvedValue(setup("openrouter", false, "jev-1.14"));
    await userEvent.click(within(entry).getByRole("button", { name: "Stop using" }));
    expect(api.setDecisionSource).toHaveBeenLastCalledWith("openrouter", null);
    expect(await within(entry).findByText("Not connected")).toBeTruthy();
  });

  it("lets a person with both keys choose who serves the decision model", async () => {
    const decision = row({
      id: "decision",
      provider: "decision",
      kind: "api_key",
      group: "Decision model",
      name: "Decision model",
      harnesses: [],
      connected: true,
      plans: [{ id: "typesafe/jev-1.14", name: "Jev 1.14 (TypeSafe)" }],
    });
    const setup = (source: string) => ({
      source,
      active: true,
      sources: [
        { id: "opencode-go", name: "OpenCode Go", connected: true, model: "jev-1.14", models: [{ id: "jev-1.14", name: "Jev 1.14" }] },
        { id: "openrouter", name: "OpenRouter", connected: true, model: "typesafe/jev-1.14", models: [] },
      ],
    });
    api.loadConnections.mockResolvedValue([...entries(), decision]);
    api.loadDecisionSetup.mockResolvedValue(setup("openrouter"));
    api.setDecisionSource.mockResolvedValue(setup("opencode-go"));
    render(<Connectors />);
    const entry = (await screen.findByText("Decision model", { selector: "strong" })).closest(".cn-row") as HTMLElement;
    const served = (await within(entry).findByLabelText("Served by")) as HTMLSelectElement;
    expect(served.value).toBe("openrouter");
    // On OpenRouter the card is as before: its own models, and Disconnect removes its key.
    expect(within(entry).getByRole("option", { name: "Jev 1.14 (default)" })).toBeTruthy();
    expect(within(entry).getByRole("button", { name: "Disconnect" })).toBeTruthy();

    await userEvent.selectOptions(served, "opencode-go");
    expect(api.setDecisionSource).toHaveBeenCalledWith("opencode-go", null);
    expect(await within(entry).findByText(/Served by your OpenCode Go key/)).toBeTruthy();
    // The OpenRouter key is kept, so nothing here removes it.
    expect(within(entry).queryByRole("button", { name: "Disconnect" })).toBeNull();
    expect(within(entry).queryByRole("button", { name: "Stop using" })).toBeNull();
  });

  it("offers plan names for a connected entry and saves the choice", async () => {
    const plans = [
      { id: "pro", name: "Pro" },
      { id: "max", name: "Max" },
    ];
    api.loadConnections.mockResolvedValue([row({ connected: true, label: "ada@example.com", plans })]);
    api.setConnectorPlan.mockResolvedValue(row({ connected: true, label: "ada@example.com", plans, plan: "max" }));
    render(<Connectors />);
    const select = (await screen.findByLabelText("Plan")) as HTMLSelectElement;
    const options = within(select).getAllByRole("option").map((option) => option.textContent);
    expect(options).toEqual(["Choose your plan", "Pro", "Max"]);
    expect(options.join(" ")).not.toMatch(/\$|\d/);

    await userEvent.selectOptions(select, "max");
    expect(api.setConnectorPlan).toHaveBeenCalledWith("claude-sub", "max");
    await waitFor(() => expect(select.value).toBe("max"));

    api.setConnectorPlan.mockResolvedValue(row({ connected: true, plans, plan: null }));
    await userEvent.selectOptions(select, "");
    expect(api.setConnectorPlan).toHaveBeenLastCalledWith("claude-sub", null);
  });

  it("has no plan picker for entries without plans or that are not connected", async () => {
    api.loadConnections.mockResolvedValue([
      row({ id: "claude-api", connected: true, plans: [] }),
      row({ id: "codex-sub", connected: false, plans: [{ id: "plus", name: "Plus" }] }),
    ]);
    render(<Connectors />);
    await screen.findAllByText("Claude subscription");
    expect(screen.queryByLabelText("Plan")).toBeNull();
  });

  it("says which Pi models are ready when only some providers are connected", async () => {
    api.loadConnections.mockResolvedValue(
      entries().map((entry) => ({ ...entry, connected: entry.id === "claude-sub" || entry.id === "opencode-go" })),
    );
    render(<Connectors />);
    expect(await screen.findByText(/Pi ready for Claude and OpenCode Go models/)).toBeTruthy();
    expect(screen.getByText(/Claude Code ready/)).toBeTruthy();
  });

  it("calls Pi ready only with every provider connected, and asks for a connector with none", async () => {
    api.loadConnections.mockResolvedValue(
      entries().map((entry) => ({ ...entry, connected: ["claude-api", "codex-sub", "opencode-go"].includes(entry.id) })),
    );
    const again = render(<Connectors />);
    expect(await screen.findByText(/^\s*Pi ready$/)).toBeTruthy();
    again.unmount();

    api.loadConnections.mockResolvedValue(entries());
    render(<Connectors />);
    expect(await screen.findByText("Pi needs a connector")).toBeTruthy();
  });

  it("has no Pi login: a leftover pi row neither makes Pi ready nor offers a pasted auth.json", async () => {
    // What a server from before the Pi login was removed would still send.
    const leftover = row({ id: "pi", provider: "pi", name: "Leftover", enables: "Pi", harnesses: ["pi"], connected: true });
    api.loadConnections.mockResolvedValue([
      ...entries().map((entry) => ({ ...entry, connected: entry.id === "opencode-go" })),
      leftover,
    ]);
    render(<Connectors />);
    expect(await screen.findByText(/Pi ready for OpenCode Go models/)).toBeTruthy();
    expect(screen.queryByText(/^\s*Pi ready$/)).toBeNull();
    expect(screen.queryByText(/Pi login/)).toBeNull();
    expect(screen.queryByText(/auth\.json/)).toBeNull();
  });

  it("still disconnects an OpenCode Go key, and connects it again with a new one", async () => {
    api.gql.mockReset();
    api.gql.mockResolvedValue({});
    api.loadConnections.mockResolvedValue(entries().map((entry) => ({ ...entry, connected: entry.id === "opencode-go" })));
    render(<Connectors />);
    const go = (await screen.findByText("OpenCode Go key")).closest(".cn-row") as HTMLElement;
    api.loadConnections.mockResolvedValue(entries());
    await userEvent.click(within(go).getByRole("button", { name: "Disconnect" }));
    expect(api.gql).toHaveBeenCalledWith(expect.stringContaining("disconnectConnection"), { id: "opencode-go" });

    const again = (await screen.findByText("OpenCode Go key")).closest(".cn-row") as HTMLElement;
    await userEvent.click(await within(again).findByRole("button", { name: "Connect" }));
    const dialog = screen.getByRole("dialog", { name: "Connect OpenCode Go key" });
    await userEvent.type(within(dialog).getByLabelText(/^API key/), "new-go-key");
    await userEvent.click(within(dialog).getByRole("button", { name: "Connect" }));
    expect(api.gql).toHaveBeenCalledWith(expect.stringContaining("setAgentKey"), { id: "opencode-go", key: "new-go-key" });
  });

  it("signs in, then closes, refreshes and says so", async () => {
    api.startSignIn.mockResolvedValue(signIn({ connectorId: "codex-sub", url: "https://auth.openai.com/codex/device", userCode: "1MRK-O9PDA" }));
    api.loadSignIn.mockResolvedValue(signIn({ connectorId: "codex-sub", state: "done" }));
    render(<Connectors />);
    await userEvent.click(await screen.findByRole("button", { name: "Sign in to Codex" }));
    expect(api.startSignIn).toHaveBeenCalledWith("codex-sub");
    expect(await screen.findByText("Signed in to Codex", {}, { timeout: 3000 })).toBeTruthy();
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(api.loadConnections).toHaveBeenCalledTimes(2);
  });
});

describe("SignInDialog", () => {
  const claude = { id: "claude-sub", name: "Claude subscription" };

  it("shows the sign-in page as a link with a copy button", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    api.startSignIn.mockResolvedValue(signIn());
    render(<SignInDialog row={claude} onClose={vi.fn()} onDone={vi.fn()} />);
    const dialog = screen.getByRole("dialog", { name: "Sign in to Claude" });
    const link = (await within(dialog).findByRole("link")) as HTMLAnchorElement;
    expect(link.href).toBe("https://claude.ai/oauth/authorize?code=true");
    expect(link.target).toBe("_blank");
    expect(link.rel).toBe("noreferrer");
    await userEvent.click(within(dialog).getByRole("button", { name: "Copy link" }));
    expect(writeText).toHaveBeenCalledWith("https://claude.ai/oauth/authorize?code=true");
    expect(await within(dialog).findByRole("button", { name: "Copied" })).toBeTruthy();
  });

  it("announces a copy politely and reads Copy again after about two seconds", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    api.startSignIn.mockResolvedValue(signIn({ userCode: "1MRK-O9PDA" }));
    render(<SignInDialog row={claude} onClose={vi.fn()} onDone={vi.fn()} />);
    const dialog = screen.getByRole("dialog", { name: "Sign in to Claude" });
    const live = dialog.querySelector("[aria-live]") as HTMLElement;
    expect(live.getAttribute("aria-live")).toBe("polite");
    expect(live.textContent).toBe("");

    await userEvent.click(await within(dialog).findByRole("button", { name: "Copy code" }));
    expect(writeText).toHaveBeenCalledWith("1MRK-O9PDA");
    await waitFor(() => expect(live.textContent).toBe("Code copied"));
    expect(within(dialog).getByRole("button", { name: "Copied" })).toBeTruthy();

    await waitFor(() => expect(within(dialog).getByRole("button", { name: "Copy code" })).toBeTruthy(), {
      timeout: 3000,
    });
    expect(live.textContent).toBe("");
  });

  it("shows a device code large, and polls until the login ends", async () => {
    api.startSignIn.mockResolvedValue(
      signIn({ connectorId: "codex-sub", url: "https://auth.openai.com/codex/device", userCode: "1MRK-O9PDA" }),
    );
    api.loadSignIn.mockResolvedValueOnce(
      signIn({ connectorId: "codex-sub", url: "https://auth.openai.com/codex/device", userCode: "1MRK-O9PDA" }),
    );
    api.loadSignIn.mockResolvedValueOnce(signIn({ connectorId: "codex-sub", state: "done" }));
    const onDone = vi.fn();
    render(<SignInDialog row={{ id: "codex-sub", name: "Codex subscription" }} onClose={vi.fn()} onDone={onDone} pollMs={10} />);
    const code = await screen.findByRole("status", { name: "Enter this code on that page" });
    expect(code.textContent).toBe("1MRK-O9PDA");
    expect(code.classList.contains("signin-code")).toBe(true);
    expect(screen.getByRole("button", { name: "Copy code" })).toBeTruthy();
    await waitFor(() => expect(onDone).toHaveBeenCalledTimes(1));
    expect(api.loadSignIn).toHaveBeenCalledWith("s1");
    expect(api.cancelSignIn).not.toHaveBeenCalled();
  });

  it("submits the code Anthropic shows", async () => {
    api.startSignIn.mockResolvedValue(signIn({ needsCode: true }));
    api.submitSignInCode.mockResolvedValue(signIn({ state: "done" }));
    const onDone = vi.fn();
    render(<SignInDialog row={claude} onClose={vi.fn()} onDone={onDone} />);
    const input = (await screen.findByLabelText("Paste the code")) as HTMLInputElement;
    expect(input.type).toBe("text");
    const submit = screen.getByRole("button", { name: "Submit" }) as HTMLButtonElement;
    expect(submit.disabled).toBe(true);
    await userEvent.type(input, "  abc#xyz ");
    await userEvent.click(submit);
    expect(api.submitSignInCode).toHaveBeenCalledWith("s1", "abc#xyz");
    await waitFor(() => expect(onDone).toHaveBeenCalledTimes(1));
  });

  it("shows why a login failed and retries", async () => {
    api.startSignIn.mockResolvedValueOnce(signIn({ state: "failed", url: null, error: "Login was refused" }));
    api.startSignIn.mockResolvedValueOnce(signIn({ id: "s2" }));
    render(<SignInDialog row={claude} onClose={vi.fn()} onDone={vi.fn()} />);
    expect((await screen.findByRole("alert")).textContent).toBe("Login was refused");
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(api.startSignIn).toHaveBeenCalledTimes(2);
    expect(await screen.findByRole("link")).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("shows a request that failed to start, with Retry", async () => {
    api.startSignIn.mockRejectedValueOnce(new Error("pi is not installed"));
    render(<SignInDialog row={claude} onClose={vi.fn()} onDone={vi.fn()} />);
    expect((await screen.findByRole("alert")).textContent).toBe("pi is not installed");
    expect(screen.getByRole("button", { name: "Retry" })).toBeTruthy();
  });

  it("cancels from the Cancel button", async () => {
    api.startSignIn.mockResolvedValue(signIn());
    const onClose = vi.fn();
    render(<SignInDialog row={claude} onClose={onClose} onDone={vi.fn()} />);
    await screen.findByRole("link");
    await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(api.cancelSignIn).toHaveBeenCalledWith("s1");
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("cancels on Escape", async () => {
    api.startSignIn.mockResolvedValue(signIn());
    const onClose = vi.fn();
    render(<SignInDialog row={claude} onClose={onClose} onDone={vi.fn()} />);
    await screen.findByRole("link");
    // A native modal turns Escape into a `cancel` event; jsdom does not, so send it.
    act(() => {
      fireEvent(screen.getByRole("dialog"), new Event("cancel", { cancelable: true }));
    });
    expect(api.cancelSignIn).toHaveBeenCalledWith("s1");
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("stops a live login when it unmounts", async () => {
    api.startSignIn.mockResolvedValue(signIn());
    const { unmount } = render(<SignInDialog row={claude} onClose={vi.fn()} onDone={vi.fn()} />);
    await screen.findByRole("link");
    unmount();
    expect(api.cancelSignIn).toHaveBeenCalledWith("s1");
  });
});

const github = (connected: boolean): ConnectorRow =>
  row({
    id: "github",
    provider: "github",
    kind: "github_app",
    group: "Source control",
    name: "GitHub",
    icon: "pr",
    desc: "Connect with a GitHub App or a personal access token.",
    enables: "Pull requests and repositories",
    connected,
    label: connected ? "hulahoop-app" : null,
    appId: connected ? "1042517" : null,
    harnesses: [],
  });

const permission = (over: Partial<GithubPermission>): GithubPermission => ({
  key: "contents",
  name: "Contents",
  needed: "write",
  granted: "write",
  ok: true,
  serves: "Pushing a task's branch and landing a merge",
  ...over,
});

const installation = (over: Partial<GithubInstallation>): GithubInstallation => ({
  id: "101",
  account: "acme",
  accountType: "Organization",
  allRepositories: true,
  suspended: false,
  permissions: [
    permission({}),
    permission({
      key: "workflows",
      name: "Workflows",
      granted: null,
      ok: false,
      serves: "Pushing a branch that changes a file under .github/workflows",
    }),
  ],
  ...over,
});

const githubRow = async () =>
  (await screen.findByText("GitHub")).closest(".cn-row") as HTMLElement;

describe("GitHub app permissions", () => {
  it("lists each needed permission as granted or missing, with what it serves", async () => {
    api.loadConnections.mockResolvedValue([github(true), ...entries()]);
    api.loadGithubInstallations.mockResolvedValue([installation({})]);
    render(<Connectors />);
    const gh = await githubRow();
    const items = await within(gh).findAllByRole("listitem");
    expect(items).toHaveLength(2);
    const contents = items.find((item) => item.textContent?.includes("Contents")) as HTMLElement;
    expect(contents).toBeTruthy();
    expect(within(contents).getByText("Granted")).toBeTruthy();
    expect(contents.textContent).toContain("Contents · write");
    expect(contents.textContent).toContain("Pushing a task's branch and landing a merge");
    const workflows = items.find((item) => item.textContent?.includes("Workflows")) as HTMLElement;
    expect(workflows).toBeTruthy();
    expect(within(workflows).getByText("Missing")).toBeTruthy();
    expect(workflows.textContent).toContain("Workflows · write");
    expect(workflows.textContent).toContain("Pushing a branch that changes a file under .github/workflows");
    expect(within(gh).getByText("1 missing")).toBeTruthy();
    expect(
      within(gh).getByText(
        "Grant the missing permissions in the app's settings on GitHub, then accept the request on each installation.",
      ),
    ).toBeTruthy();
  });

  it("says a too-weak grant has one level and needs another", async () => {
    api.loadConnections.mockResolvedValue([github(true), ...entries()]);
    api.loadGithubInstallations.mockResolvedValue([
      installation({
        permissions: [
          permission({
            key: "pull_requests",
            name: "Pull requests",
            granted: "read",
            ok: false,
            serves: "Opening and updating pull requests",
          }),
        ],
      }),
    ]);
    render(<Connectors />);
    const gh = await githubRow();
    expect(await within(gh).findByText("Has read, needs write")).toBeTruthy();
  });

  it("shows whether each installation covers all repositories or a chosen list", async () => {
    api.loadConnections.mockResolvedValue([github(true), ...entries()]);
    api.loadGithubInstallations.mockResolvedValue([
      installation({ id: "101", account: "acme", allRepositories: true }),
      installation({ id: "202", account: "rezmuh", accountType: "User", allRepositories: false, suspended: true }),
    ]);
    render(<Connectors />);
    const gh = await githubRow();
    const acme = (await within(gh).findByText("acme")).closest(".cn-perm-head") as HTMLElement;
    expect(acme).toBeTruthy();
    expect(within(acme).getByText(/All repositories/)).toBeTruthy();
    const mine = within(gh).getByText("rezmuh").closest(".cn-perm-head") as HTMLElement;
    expect(mine).toBeTruthy();
    expect(within(mine).getByText(/Selected repositories/)).toBeTruthy();
    expect(within(mine).getByText("Suspended")).toBeTruthy();
    expect(within(acme).queryByText("Suspended")).toBeNull();
  });

  it("shows a load error and keeps the row connected", async () => {
    api.loadConnections.mockResolvedValue([github(true), ...entries()]);
    api.loadGithubInstallations.mockRejectedValue(new Error("github would not list the app's installations"));
    render(<Connectors />);
    const gh = await githubRow();
    const alert = await within(gh).findByRole("alert");
    expect(alert.textContent).toBe(
      "Could not read the app's permissions: github would not list the app's installations",
    );
    expect(within(gh).getByText(/Connected/)).toBeTruthy();
  });

  it("says the app is not installed anywhere when the list is empty", async () => {
    api.loadConnections.mockResolvedValue([github(true), ...entries()]);
    render(<Connectors />);
    const gh = await githubRow();
    expect(
      await within(gh).findByText(
        "The app is not installed on any account yet. Install it on GitHub, then check again.",
      ),
    ).toBeTruthy();
  });

  it("never asks for permissions while the GitHub row is not connected", async () => {
    api.loadConnections.mockResolvedValue([github(false), ...entries()]);
    render(<Connectors />);
    await githubRow();
    await screen.findByText("Claude subscription");
    expect(api.loadGithubInstallations).not.toHaveBeenCalled();
    expect(screen.queryByText("Check again")).toBeNull();
  });

  it("checks again on request", async () => {
    api.loadConnections.mockResolvedValue([github(true), ...entries()]);
    api.loadGithubInstallations.mockResolvedValue([installation({})]);
    render(<Connectors />);
    const gh = await githubRow();
    await within(gh).findAllByRole("listitem");
    expect(api.loadGithubInstallations).toHaveBeenCalledTimes(1);
    await userEvent.click(within(gh).getByRole("button", { name: "Check again" }));
    await waitFor(() => expect(api.loadGithubInstallations).toHaveBeenCalledTimes(2));
  });
});

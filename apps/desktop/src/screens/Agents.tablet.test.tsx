/**
 * Agents at 820 on a tablet (iPad piece 3, D1 and D2): the first agent shows
 * beside the roster in a detail pane titled Agent; its close button removes
 * the agent and sets `nodetail`, with no card marked; picking a card brings it
 * back; a closed Agents screen stays closed after leaving it.
 */
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { Agent, ConnectorRow, ModelOption } from "../api";

const api = vi.hoisted(() => ({
  gql: vi.fn(),
  loadConnections: vi.fn(),
  loadModels: vi.fn(),
  setAgentInstructions: vi.fn(),
  setAgentSkills: vi.fn(),
}));

vi.mock("../api", () => api);

vi.mock("../ws", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../ws")>()),
  useRunDiff: () => ({ patch: "", live: false, updatedAt: null, error: null, reconnecting: false }),
}));

import { atTablet, leaveTablet } from "../test/tablet";
import Agents from "./Agents";

// jsdom has <dialog> but not its modal methods.
beforeAll(() => {
  HTMLDialogElement.prototype.showModal = function showModal(this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
  HTMLDialogElement.prototype.close = function close(this: HTMLDialogElement) {
    this.removeAttribute("open");
    this.dispatchEvent(new Event("close"));
  };
});

const connections = (): ConnectorRow[] => [
  {
    id: "claude-sub",
    provider: "claude-sub",
    kind: "subscription",
    group: "Agent access",
    name: "Claude subscription",
    icon: "spark",
    desc: "",
    enables: "",
    connected: true,
    label: null,
    appId: null,
    connectedAt: null,
    harnesses: ["claude_code", "pi"],
    plans: [],
    plan: null,
  },
];

const model: ModelOption = {
  id: "anthropic/claude-sonnet-4",
  label: "claude-sonnet-4",
  provider: "anthropic",
  costIn: null,
  costOut: null,
  contextWindow: null,
};

const agent = (over: Partial<Agent> = {}): Agent => ({
  id: "a1",
  name: "Builder",
  adapter: "pi",
  model: "anthropic/claude-sonnet-4",
  connector: null,
  agentsMd: "",
  skills: [],
  ...over,
});

const agents = [agent(), agent({ id: "a2", name: "Reviewer" })];

function open(focusAgentId: string | null = null) {
  return render(
    <Agents
      workspaceId="w1"
      agents={agents}
      skills={[]}
      issues={[]}
      runs={[]}
      repoId={null}
      projectId={null}
      focusAgentId={focusAgentId}
      onChanged={vi.fn()}
      onOpenSkills={vi.fn()}
      onOpenIssue={vi.fn()}
      onOpenConnectors={vi.fn()}
    />,
  );
}

const cards = () => [...document.querySelectorAll<HTMLElement>(".roster .acard")];
const cardFor = (name: string) => cards().find((card) => card.textContent?.includes(name)) as HTMLElement;
const marked = () => cards().filter((card) => card.getAttribute("aria-selected") === "true");
const split = () => document.querySelector(".agents-screen .split") as HTMLElement;
const agentPane = () => document.querySelector<HTMLElement>(".agent-pane");
const closeButton = () => screen.queryByRole("button", { name: "Close Agents detail" });

beforeEach(async () => {
  api.gql.mockImplementation(async (query: string) => (query.includes("connections") ? { connections: connections() } : {}));
  api.loadConnections.mockImplementation(async () => connections());
  api.loadModels.mockImplementation(async () => [model]);
  await atTablet();
});
afterEach(() => leaveTablet());

describe("Agents on a tablet", () => {
  it("shows the first agent beside the roster, in a pane titled Agent with a close button", async () => {
    open();
    await waitFor(() => expect(cards()).toHaveLength(2));
    expect(split().classList.contains("nodetail")).toBe(false);
    const pane = document.querySelector(".split .detail-pane") as HTMLElement;
    expect(pane).toBeTruthy();
    expect(pane.querySelector(".detail-pane-title")?.textContent).toBe("Agent");
    expect(within(pane).getByRole("button", { name: "Close Agents detail" })).toBeTruthy();
    expect(pane.querySelector(".agent-pane h2")?.textContent).toBe("Builder");
    expect(marked().map((card) => card.textContent?.includes("Builder"))).toEqual([true]);
  });

  it("removes the agent on close, sets nodetail and marks no card", async () => {
    open();
    await userEvent.click(await screen.findByRole("button", { name: "Close Agents detail" }));
    expect(agentPane()).toBeNull();
    expect(document.querySelector(".detail-pane")).toBeNull();
    expect(split().classList.contains("nodetail")).toBe(true);
    expect(cards()).toHaveLength(2);
    expect(marked()).toHaveLength(0);
  });

  it("brings the pane back with the picked agent", async () => {
    open();
    await userEvent.click(await screen.findByRole("button", { name: "Close Agents detail" }));
    await userEvent.click(cardFor("Reviewer"));
    expect(split().classList.contains("nodetail")).toBe(false);
    expect(agentPane()?.querySelector("h2")?.textContent).toBe("Reviewer");
    expect(closeButton()).toBeTruthy();
    expect(marked().map((card) => card.textContent?.includes("Reviewer"))).toEqual([true]);
  });

  it("opens the pane on an agent the app asks to focus", async () => {
    const first = open();
    await userEvent.click(await screen.findByRole("button", { name: "Close Agents detail" }));
    first.unmount();
    open("a2");
    await waitFor(() => expect(agentPane()?.querySelector("h2")?.textContent).toBe("Reviewer"));
    expect(split().classList.contains("nodetail")).toBe(false);
  });

  it("is still closed after leaving the screen and coming back", async () => {
    const first = open();
    await userEvent.click(await screen.findByRole("button", { name: "Close Agents detail" }));
    first.unmount();
    open();
    await waitFor(() => expect(cards()).toHaveLength(2));
    expect(agentPane()).toBeNull();
    expect(split().classList.contains("nodetail")).toBe(true);
    expect(marked()).toHaveLength(0);
  });
});

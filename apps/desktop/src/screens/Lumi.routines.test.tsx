/**
 * Routines in Lumi's panel: the card under a reply that created one, a report
 * drawn as Lumi speaking first, the unread badge and notice on the closed
 * pill, and reports never passing for an answer to a question.
 */
import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({
  askLumi: vi.fn(),
  loadLumiMessages: vi.fn(),
}));
const lumiApi = vi.hoisted(() => ({ undoLumiAction: vi.fn() }));
const routineApi = vi.hoisted(() => ({ updateRoutine: vi.fn() }));

vi.mock("../api", () => api);
vi.mock("../lumiApi", () => lumiApi);
vi.mock("../routineApi", () => routineApi);

import Lumi from "./Lumi";
import type { LumiMessage } from "../api";
import type { LumiAction } from "../lumiApi";
import type { CreatedRoutine } from "../routineApi";
import { announce } from "../changes";

const workspace = {
  id: "w",
  name: "Garden club",
  slug: "garden",
  defaultPrefix: "GC",
  lumiHarness: "pi",
  lumiModel: "some-provider/some-model",
  timeZone: null,
};

const SEEN_KEY = "hulahoop.lumi.seen.w";

function message(id: string, role: "user" | "lumi", body: string, createdAt: string, over: Partial<LumiMessage> = {}): LumiMessage {
  return {
    id,
    role,
    body,
    context: null,
    createdAt,
    askedBy: null,
    reading: null,
    sources: [],
    artifactSources: [],
    actions: [],
    chips: [],
    skipped: [],
    routineId: null,
    title: null,
    createdRoutines: [],
    ...over,
  };
}

function report(id: string, title: string, createdAt: string, over: Partial<LumiMessage> = {}): LumiMessage {
  return message(id, "lumi", `The ${title} body.`, createdAt, { routineId: "r1", title, ...over });
}

const created: LumiAction = {
  id: "call-1",
  state: "done",
  text: "Created the routine Garden recap",
  activity: "created a routine",
  reason: null,
  group: null,
  task: null,
  undo: "available",
  for: "Dana",
  forMe: true,
  createdAt: "2026-12-09T10:00:01Z",
} as LumiAction;

const garden: CreatedRoutine = { id: "r1", name: "Garden recap", schedule: "Daily at 18:00", at: "18:00", deleted: false };

const question = message("q", "user", "set up a daily garden recap", "2026-12-09T10:00:00Z");
const answer = message("a", "lumi", "Here is your routine.", "2026-12-09T10:00:05Z");
const older = report("m1", "Garden recap · 11 Dec", "2026-12-11T18:00:00Z");
const newer = report("m2", "Garden recap · 12 Dec", "2026-12-12T18:00:00.5Z");

function panel(open: boolean, onOpenRoutine = vi.fn(), ws = workspace) {
  return (
    <Lumi
      workspace={ws}
      context="the board"
      open={open}
      onToggle={() => {}}
      onActed={() => {}}
      onOpenSettings={() => {}}
      onOpenIssue={() => {}}
      onOpenArtifact={() => {}}
      onOpenRoutine={onOpenRoutine}
    />
  );
}

function renderLumi(open: boolean) {
  const onOpenRoutine = vi.fn();
  const view = render(panel(open, onOpenRoutine));
  return { ...view, onOpenRoutine };
}

function bot(container: HTMLElement, id: string): HTMLElement {
  const node = container.querySelector<HTMLElement>(`.as-m.bot[data-message-id="${id}"]`);
  if (!node) throw new Error(`no message ${id}`);
  return node;
}

const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 20)));

beforeEach(() => {
  localStorage.clear();
  vi.resetAllMocks();
  Element.prototype.scrollIntoView = () => {};
});

describe("the card for a routine Lumi created", () => {
  it("sits under the reply's action list and opens the routine", async () => {
    api.loadLumiMessages.mockResolvedValue([question, { ...answer, actions: [created], createdRoutines: [garden] }]);
    const { container, onOpenRoutine } = renderLumi(true);
    await screen.findByText("Here is your routine.");
    const reply = bot(container, "a");
    const actions = reply.querySelector(".as-acts");
    const card = reply.querySelector(".as-rt");
    if (!actions || !card) throw new Error("no action list or no card");
    expect(actions.compareDocumentPosition(card) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(card.textContent).toContain("“Garden recap”");
    expect(card.textContent).toContain("Daily at 18:00 · posts here");
    await userEvent.click(within(reply).getByRole("button", { name: "Open routine" }));
    expect(onOpenRoutine).toHaveBeenCalledWith("r1");
  });

  it("draws no card under a reply that created none", async () => {
    api.loadLumiMessages.mockResolvedValue([question, answer]);
    const { container } = renderLumi(true);
    await screen.findByText("Here is your routine.");
    expect(container.querySelector(".as-rt")).toBeNull();
  });

  it("reloads the panel when routines change, so a deleted routine's card says so", async () => {
    api.loadLumiMessages.mockResolvedValue([question, { ...answer, createdRoutines: [garden] }]);
    const { container } = renderLumi(true);
    await screen.findByText("Here is your routine.");
    api.loadLumiMessages.mockResolvedValue([question, { ...answer, createdRoutines: [{ ...garden, deleted: true }] }]);
    await act(async () => {
      announce({ tables: ["routines"], issueIds: [], runIds: [], reloadAll: false });
    });
    await within(bot(container, "a")).findByText("That routine was deleted.");
  });
});

describe("a routine's report in the panel", () => {
  it("shows the routine tag, its title, its body and its action rows", async () => {
    api.loadLumiMessages.mockResolvedValue([question, answer, { ...older, actions: [created] }]);
    const { container } = renderLumi(true);
    await screen.findByText(/Garden recap · 11 Dec body/);
    const node = bot(container, "m1");
    const head = node.querySelector<HTMLElement>(".as-from");
    expect(head?.querySelector(".chip.info")?.textContent).toBe("routine");
    expect(head?.querySelector("strong")?.textContent).toBe("Garden recap · 11 Dec");
    expect(node.querySelectorAll(".as-acts .as-act")).toHaveLength(1);
    expect(within(node).getByRole("button", { name: "Full report" })).toBeTruthy();
  });

  it("draws an ordinary reply with no tag and no Full report", async () => {
    api.loadLumiMessages.mockResolvedValue([question, answer]);
    const { container } = renderLumi(true);
    await screen.findByText("Here is your routine.");
    const node = bot(container, "a");
    expect(node.querySelector(".as-from")).toBeNull();
    expect(within(node).queryByRole("button", { name: "Full report" })).toBeNull();
  });

  it("Full report makes the panel wide", async () => {
    api.loadLumiMessages.mockResolvedValue([older]);
    const { container } = renderLumi(true);
    await screen.findByText(/Garden recap · 11 Dec body/);
    expect(container.querySelector("aside")?.className).toBe("as-panel");
    await userEvent.click(screen.getByRole("button", { name: "Full report" }));
    expect(container.querySelector("aside")?.className).toBe("as-panel wide");
  });
});

describe("unread reports on the closed pill", () => {
  it("counts the reports newer than the stored value and names the newer one", async () => {
    localStorage.setItem(SEEN_KEY, "2026-12-10T00:00:00Z");
    api.loadLumiMessages.mockResolvedValue([question, answer, older, newer]);
    const { container } = renderLumi(false);
    const badge = await vi.waitFor(() => {
      const node = container.querySelector<HTMLElement>(".as-badge");
      if (!node) throw new Error("no badge yet");
      return node;
    });
    expect(badge.textContent).toBe("2");
    expect(badge.getAttribute("aria-label")).toBe("2 unread reports in Lumi");
    expect(screen.getByRole("button", { name: "Open Lumi: Garden recap · 12 Dec" })).toBeTruthy();
    expect(container.querySelector(".as-pill kbd")).toBeNull();
  });

  it("opening the panel clears both, and closing again shows neither", async () => {
    localStorage.setItem(SEEN_KEY, "2026-12-10T00:00:00Z");
    api.loadLumiMessages.mockResolvedValue([question, answer, older, newer]);
    const { container, rerender, onOpenRoutine } = renderLumi(false);
    await vi.waitFor(() => expect(container.querySelector(".as-badge")).not.toBeNull());
    rerender(panel(true, onOpenRoutine));
    await screen.findByText(/Garden recap · 12 Dec body/);
    await vi.waitFor(() => expect(localStorage.getItem(SEEN_KEY)).toBe(newer.createdAt));
    rerender(panel(false, onOpenRoutine));
    await settle();
    expect(container.querySelector(".as-pill")).not.toBeNull();
    expect(container.querySelector(".as-badge")).toBeNull();
    expect(container.querySelector(".as-peek")).toBeNull();
    expect(container.querySelector(".as-pill kbd")?.textContent).toBe("⌘J");
  });

  it("with nothing stored, shows no badge and stores the newest message's time", async () => {
    api.loadLumiMessages.mockResolvedValue([question, answer, older, newer]);
    const { container } = renderLumi(false);
    await vi.waitFor(() => expect(localStorage.getItem(SEEN_KEY)).toBe(newer.createdAt));
    await settle();
    expect(container.querySelector(".as-badge")).toBeNull();
    expect(container.querySelector(".as-peek")).toBeNull();
  });

  it("does not store one workspace's time under another's while the other loads", async () => {
    localStorage.setItem(SEEN_KEY, "2026-12-10T00:00:00Z");
    api.loadLumiMessages.mockImplementation((id: string) =>
      id === "w" ? Promise.resolve([question, answer, older, newer]) : new Promise(() => {}),
    );
    const { container, rerender, onOpenRoutine } = renderLumi(false);
    await vi.waitFor(() => expect(container.querySelector(".as-badge")).not.toBeNull());
    rerender(panel(false, onOpenRoutine, { ...workspace, id: "w2" }));
    await settle();
    expect(localStorage.getItem("hulahoop.lumi.seen.w2")).toBeNull();
    expect(container.querySelector(".as-badge")).toBeNull();
    expect(localStorage.getItem(SEEN_KEY)).toBe("2026-12-10T00:00:00Z");
  });
});

describe("reports do not pass for an answer", () => {
  it("a report loaded after a question keeps Lumi thinking", async () => {
    api.loadLumiMessages.mockResolvedValue([answer, message("q2", "user", "how are the roses?", "2026-12-12T09:00:00Z"), newer]);
    renderLumi(true);
    const status = await screen.findByRole("status");
    expect(status.textContent).toContain("Thinking…");
    await userEvent.type(screen.getByLabelText("Message Lumi"), "and the tulips?");
    expect((screen.getByRole("button", { name: "Send" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("a report after an answer does not start the thinking row", async () => {
    api.loadLumiMessages.mockResolvedValue([question, answer, newer]);
    renderLumi(true);
    await screen.findByText(/Garden recap · 12 Dec body/);
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("a report as the last message offers no chips, neither its own nor an earlier reply's", async () => {
    api.loadLumiMessages.mockResolvedValue([
      question,
      { ...answer, chips: ["Show the roses"] },
      { ...newer, chips: ["A report chip"] },
    ]);
    renderLumi(true);
    await screen.findByText(/Garden recap · 12 Dec body/);
    expect(screen.queryByRole("button", { name: "Show the roses" })).toBeNull();
    expect(screen.queryByRole("button", { name: "A report chip" })).toBeNull();
  });

  it("an ordinary last reply still offers its chips", async () => {
    api.loadLumiMessages.mockResolvedValue([older, question, { ...answer, chips: ["Show the roses"] }]);
    renderLumi(true);
    await screen.findByText("Here is your routine.");
    expect(screen.getByRole("button", { name: "Show the roses" })).toBeTruthy();
  });
});

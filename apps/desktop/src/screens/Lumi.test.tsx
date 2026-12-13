import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import css from "../styles.css?raw";

const api = vi.hoisted(() => ({
  askLumi: vi.fn(),
  loadLumiMessages: vi.fn(),
}));
const lumiApi = vi.hoisted(() => ({ undoLumiAction: vi.fn() }));

vi.mock("../api", () => api);
vi.mock("../lumiApi", () => lumiApi);

import Lumi from "./Lumi";
import type { LumiAction, LumiSkipped } from "../lumiApi";
import type { LumiArtifactSource } from "../api";
import type { CreatedRoutine } from "../routineApi";
import { publishTaskLinks } from "../taskLinks";
import { announce } from "../changes";

/** The declarations of every rule whose selector list is exactly `selector`. */
function rulesFor(selector: string): string[] {
  const found: string[] = [];
  const plain = css.replace(/\/\*[\s\S]*?\*\//g, "");
  for (const match of plain.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    if (match[1].trim() === selector) found.push(match[2]);
  }
  return found;
}

const REPLY = [
  "## The board",
  "",
  "**HUL-3** waits on review; `unknown-7` and ABC-9 are not tasks here.",
  "",
  "- Plan HUL-4 first",
  "- Then the rest",
  "",
  "| Task | Status |",
  "| --- | --- |",
  "| HUL-4 | todo |",
  "",
  "Run `just test HUL-3` before you land.",
  "",
  "```sh",
  "just lint",
  "```",
].join("\n");

const workspace = {
  id: "w",
  name: "Hulahoop",
  slug: "hulahoop",
  defaultPrefix: "HUL",
  lumiHarness: "pi",
  lumiModel: "opencode-go/deepseek-v4.1-flash",
  timeZone: null,
};

function message(id: string, role: "user" | "lumi", body: string) {
  return {
    id,
    role,
    body,
    context: null,
    createdAt: "2026-12-04T10:00:00Z",
    askedBy: null,
    reading: null as { issueId: string; key: string; title: string } | null,
    sources: [] as { issueId: string; key: string; title: string }[],
    artifactSources: [] as LumiArtifactSource[],
    actions: [] as LumiAction[],
    chips: [] as string[],
    skipped: [] as LumiSkipped[],
    routineId: null as string | null,
    title: null as string | null,
    createdRoutines: [] as CreatedRoutine[],
  };
}

function renderLumi(onOpenTask = vi.fn(), onActed = vi.fn()) {
  const onOpenIssue = vi.fn();
  publishTaskLinks({ keys: ["HUL-3", "HUL-4"], open: onOpenTask });
  const { container } = render(
    <Lumi
      workspace={workspace}
      context="the board"
      open
      onToggle={() => {}}
      onActed={onActed}
      onOpenSettings={() => {}}
      onOpenIssue={onOpenIssue}
      onOpenArtifact={() => {}}
      onOpenRoutine={() => {}}
    />,
  );
  return { container, onOpenTask, onOpenIssue, onActed };
}

beforeEach(() => {
  vi.resetAllMocks();
  api.loadLumiMessages.mockResolvedValue([
    message("q", "user", "what is on the **board**?"),
    message("a", "lumi", REPLY),
  ]);
});

/** Lumi's reply, once it has been loaded and rendered. */
async function reply(container: HTMLElement): Promise<HTMLElement> {
  await screen.findByText(/waits on review/);
  const bot = container.querySelector<HTMLElement>(".as-m.bot .as-md");
  if (!bot) throw new Error("no reply rendered");
  return bot;
}

describe("Lumi's reply", () => {
  it("renders as markdown: heading, bold, list, table, inline code and code block", async () => {
    const { container } = renderLumi();
    const bot = await reply(container);
    expect(bot.querySelector("h2")?.textContent).toBe("The board");
    expect(bot.querySelector("strong")).not.toBeNull();
    expect(bot.querySelectorAll("li")).toHaveLength(2);
    expect(bot.querySelector("table")).not.toBeNull();
    expect(bot.querySelector("code")).not.toBeNull();
    expect(bot.querySelector("pre")?.textContent).toContain("just lint");
    expect(bot.textContent).not.toContain("**");
    expect(bot.textContent).not.toContain("| --- |");
    expect(bot.textContent).not.toContain("## ");
  });

  it("leaves the person's own question as plain text", async () => {
    const { container } = renderLumi();
    await reply(container);
    expect(screen.getByText("what is on the **board**?")).toBeTruthy();
  });

  it("turns the workspace's task keys into links that open the task", async () => {
    const { container, onOpenTask } = renderLumi();
    const bot = await reply(container);
    const links = [
      ...bot.querySelectorAll<HTMLAnchorElement>("a[data-task-key]"),
    ];
    expect(links.map((link) => link.dataset.taskKey).sort()).toEqual([
      "HUL-3",
      "HUL-4",
      "HUL-4",
    ]);
    expect(links.every((link) => !link.target)).toBe(true);
    await userEvent.click(
      links.find((link) => link.dataset.taskKey === "HUL-3")!,
    );
    expect(onOpenTask).toHaveBeenCalledWith("HUL-3");
  });

  it("leaves unknown keys and keys inside code as text", async () => {
    const { container } = renderLumi();
    const bot = await reply(container);
    const keys = [...bot.querySelectorAll<HTMLElement>("[data-task-key]")].map(
      (link) => link.dataset.taskKey,
    );
    expect(keys).not.toContain("ABC-9");
    expect(keys).not.toContain("UNKNOWN-7");
    expect(bot.querySelector("code [data-task-key]")).toBeNull();
  });
});

const EX3 = { issueId: "i3", key: "EX-3", title: "Paint the shed before the rain" };
const EX7 = { issueId: "i7", key: "EX-7", title: "Count the garden gnomes" };

describe("Lumi's reading state", () => {
  it("shows Thinking… as a status while an answer is owed and nothing is read yet", async () => {
    api.loadLumiMessages.mockResolvedValue([message("q", "user", "why did it fail?")]);
    renderLumi();
    const status = await screen.findByRole("status");
    expect(status.textContent).toContain("Thinking…");
  });

  it("names the task Lumi is reading", async () => {
    const question = { ...message("q", "user", "why did it fail?"), reading: EX3 };
    api.loadLumiMessages.mockResolvedValue([question]);
    renderLumi();
    const status = await screen.findByRole("status");
    expect(status.textContent).toContain("Reading EX-3…");
    expect(status.textContent).not.toContain("Thinking…");
    expect(status.querySelector('.as-spin[aria-hidden="true"]')).not.toBeNull();
  });

  it("reloads the panel when Lumi makes a tool call", async () => {
    renderLumi();
    await screen.findByText(/waits on review/);
    const before = api.loadLumiMessages.mock.calls.length;
    await act(async () => {
      announce({ tables: ["mcp_calls"], issueIds: [], runIds: [], reloadAll: false });
    });
    expect(api.loadLumiMessages.mock.calls.length).toBeGreaterThan(before);
  });
});

describe("Lumi's sources", () => {
  it("lists the tasks an answer read and opens one on click", async () => {
    const answer = { ...message("a", "lumi", "It failed on the lint."), sources: [EX3, EX7] };
    api.loadLumiMessages.mockResolvedValue([message("q", "user", "why?"), answer]);
    const { container, onOpenIssue } = renderLumi();
    await screen.findByText("It failed on the lint.");
    const box = container.querySelector<HTMLElement>(".as-m.bot .as-src");
    if (!box) throw new Error("no sources rendered");
    expect(within(box).getByText("Sources:")).toBeTruthy();
    const links = within(box).getAllByRole("button");
    expect(links.map((link) => link.textContent)).toEqual(["EX-3", "EX-7"]);
    expect(links.every((link) => link.classList.contains("linkbtn"))).toBe(true);
    expect(links[0].getAttribute("title")).toBe(EX3.title);
    await userEvent.click(links[1]);
    expect(onOpenIssue).toHaveBeenCalledWith("i7");
  });

  it("shows no Sources line for an answer that read nothing", async () => {
    renderLumi();
    await screen.findByText(/waits on review/);
    expect(screen.queryByText("Sources:")).toBeNull();
  });
});

describe("Lumi styles", () => {
  // jsdom does no layout, so the guard is the declaration itself: an implicit
  // `auto` column grows to the unwrapped "Looking at" line and clips Send.
  it("keeps a long context line from widening the panel", () => {
    const panel = rulesFor(".as-panel").join(";");
    expect(panel).toMatch(/grid-template-columns:\s*minmax\(0,\s*1fr\)/);
  });

  // A message's column is `auto` unless it says otherwise, and an `auto`
  // column grows to its widest line: a wide table or code line would push
  // the panel sideways instead of scrolling in its own box.
  it("keeps a wide table or code block inside the message", () => {
    expect(rulesFor(".as-c").join(";")).toMatch(
      /grid-template-columns:\s*minmax\(0,\s*1fr\)/,
    );
    const md = rulesFor(".as-md").join(";");
    expect(md).not.toMatch(/pre-wrap/);
    expect(md).toMatch(/min-width:\s*0/);
    const table = rulesFor(".richtext-prose table").join(";");
    expect(table).toMatch(/overflow-x:\s*auto/);
    expect(table).toMatch(/max-width:\s*100%/);
    const pre = rulesFor(".md.richtext-prose pre").join(";");
    expect(pre).toMatch(/overflow-x:\s*auto/);
    expect(pre).toMatch(/max-width:\s*100%/);
  });
});

const EX4 = { issueId: "i4", key: "EX-4", title: "Sweep the porch" };

function action(over: Partial<LumiAction> = {}): LumiAction {
  return {
    id: "call-1",
    state: "done",
    text: "Moved EX-3 to todo",
    activity: "moved this task to todo",
    reason: null,
    group: null,
    task: EX3,
    undo: "available",
    for: "Dana",
    forMe: true,
    createdAt: "2026-12-04T10:00:01Z",
    ...over,
  };
}

/** A conversation whose one reply carries `over` (actions, skipped entries, chips). */
function acted(over: Partial<ReturnType<typeof message>>) {
  return [message("q", "user", "tidy up"), { ...message("a", "lumi", "Here is what I did."), ...over }];
}

/** The action list of the reply, once rendered. */
async function actionList(container: HTMLElement): Promise<HTMLElement> {
  await screen.findByText("Here is what I did.");
  const list = container.querySelector<HTMLElement>(".as-m.bot .as-acts");
  if (!list) throw new Error("no action list rendered");
  return list;
}

/** The `.as-act` row whose text contains `text`. */
function rowWith(list: HTMLElement, text: string): HTMLElement {
  const row = [...list.querySelectorAll<HTMLElement>(".as-act")].find((el) => el.textContent?.includes(text));
  if (!row) throw new Error(`no row with ${text}`);
  return row;
}

describe("Lumi's actions", () => {
  it("lists a done, a skipped and a refused row, each with its word and reason", async () => {
    api.loadLumiMessages.mockResolvedValue(
      acted({
        actions: [
          action({ id: "c1", text: "Moved EX-3 to todo" }),
          action({ id: "c2", state: "refused", text: "Start EX-4", task: EX4, reason: "EX-4 is already running", undo: "none" }),
        ],
        skipped: [{ task: EX7, reason: "it is already done" }],
      }),
    );
    const { container } = renderLumi();
    const list = await actionList(container);

    const done = rowWith(list, "Moved");
    expect(done.classList.contains("done")).toBe(true);
    expect(done.querySelector(".sr-only")?.textContent).toMatch(/^Done:/);

    const refused = rowWith(list, "Start");
    expect(refused.classList.contains("fail")).toBe(true);
    expect(refused.querySelector(".sr-only")?.textContent).toMatch(/^Refused:/);
    expect(refused.textContent).toContain("EX-4 is already running");

    const skipped = rowWith(list, "EX-7");
    expect(skipped.classList.contains("skip")).toBe(true);
    expect(skipped.querySelector(".sr-only")?.textContent).toMatch(/^Skipped:/);
    expect(skipped.textContent).toContain("it is already done");
  });

  it("opens the task named in a row", async () => {
    api.loadLumiMessages.mockResolvedValue(acted({ actions: [action()] }));
    const { container, onOpenIssue } = renderLumi();
    const list = await actionList(container);
    await userEvent.click(within(list).getByRole("button", { name: "EX-3" }));
    expect(onOpenIssue).toHaveBeenCalledWith("i3");
  });

  it("lists grouped rows under their heading", async () => {
    api.loadLumiMessages.mockResolvedValue(
      acted({
        actions: [
          action({ id: "c1", text: "Moved EX-3 to todo" }),
          action({ id: "c2", text: "Created EX-4", task: EX4, group: "New sub-tasks" }),
          action({ id: "c3", text: "Created EX-7", task: EX7, group: "New sub-tasks" }),
        ],
      }),
    );
    const { container } = renderLumi();
    const list = await actionList(container);
    const groups = [...list.querySelectorAll<HTMLElement>(".as-g")];
    const subTasks = groups.find((group) => group.querySelector(".as-gh")?.textContent === "New sub-tasks");
    if (!subTasks) throw new Error("no New sub-tasks group");
    expect(subTasks.querySelectorAll(".as-act")).toHaveLength(2);
    expect(subTasks.textContent).not.toContain("Moved");
  });

  it("undoes a row: the mutation runs, the row reads Undone and the board reloads", async () => {
    api.loadLumiMessages.mockResolvedValue(acted({ actions: [action({ id: "call-9" })] }));
    lumiApi.undoLumiAction.mockResolvedValue(action({ id: "call-9", undo: "undone" }));
    const { container, onActed } = renderLumi();
    const list = await actionList(container);
    await userEvent.click(within(rowWith(list, "Moved")).getByRole("button", { name: "Undo" }));
    expect(lumiApi.undoLumiAction).toHaveBeenCalledWith("call-9");
    const row = rowWith(await actionList(container), "Moved");
    await vi.waitFor(() => expect(row.textContent).toContain("Undone"));
    expect(within(row).queryByRole("button", { name: "Undo" })).toBeNull();
    await vi.waitFor(() => expect(onActed).toHaveBeenCalled());
  });

  it("shows a refused Undo under the row and keeps Undo", async () => {
    api.loadLumiMessages.mockResolvedValue(acted({ actions: [action()] }));
    lumiApi.undoLumiAction.mockRejectedValue(new Error("EX-3 has moved on since"));
    const { container } = renderLumi();
    const list = await actionList(container);
    const row = rowWith(list, "Moved");
    await userEvent.click(within(row).getByRole("button", { name: "Undo" }));
    const alert = await within(row).findByRole("alert");
    expect(alert.textContent).toContain("EX-3 has moved on since");
    expect(within(row).getByRole("button", { name: "Undo" })).toBeTruthy();
  });

  it("says a row that can never be undone cannot be, with no Undo", async () => {
    api.loadLumiMessages.mockResolvedValue(acted({ actions: [action({ text: "Cancelled the run of EX-3", undo: "never" })] }));
    const { container } = renderLumi();
    const row = rowWith(await actionList(container), "Cancelled");
    expect(row.textContent).toContain("This can't be undone.");
    expect(within(row).queryByRole("button", { name: "Undo" })).toBeNull();
  });

  it("has no Apply step anywhere, and the greeting does not ask for one", async () => {
    api.loadLumiMessages.mockResolvedValue(acted({ actions: [action()] }));
    const { container } = renderLumi();
    await actionList(container);
    expect(screen.queryByRole("button", { name: /Apply/ })).toBeNull();
    expect(screen.queryByRole("button", { name: "Not now" })).toBeNull();
    const greeting = container.querySelector(".as-greeting")?.textContent ?? "";
    expect(greeting).not.toMatch(/Apply/);
    expect(greeting).toContain("I do it at once and show what I changed, with Undo where I can");
  });

  it("reloads the board when a reload brings a new message with actions, not on the first load", async () => {
    api.loadLumiMessages.mockResolvedValue(acted({ actions: [action()] }));
    const { container, onActed } = renderLumi();
    await actionList(container);
    expect(onActed).not.toHaveBeenCalled();
    api.loadLumiMessages.mockResolvedValue([
      ...acted({ actions: [action()] }),
      message("q2", "user", "and EX-4"),
      { ...message("a2", "lumi", "Moved that one too."), actions: [action({ id: "call-2", text: "Moved EX-4 to todo", task: EX4 })] },
    ]);
    await act(async () => {
      announce({ tables: ["lumi_messages"], issueIds: [], runIds: [], reloadAll: false });
    });
    await screen.findByText("Moved that one too.");
    await vi.waitFor(() => expect(onActed).toHaveBeenCalledTimes(1));
  });
});

describe("Lumi's quick replies", () => {
  it("draws the last reply's chips, and picking one asks it", async () => {
    api.loadLumiMessages.mockResolvedValue([
      message("q1", "user", "what now?"),
      { ...message("a1", "lumi", "First answer."), chips: ["An old chip"] },
      message("q2", "user", "and then?"),
      { ...message("a2", "lumi", "Here is what I did."), chips: ["Start EX-3", "Show the board"] },
    ]);
    api.askLumi.mockResolvedValue(message("q3", "user", "Start EX-3"));
    renderLumi();
    await screen.findByText("Here is what I did.");
    expect(screen.queryByRole("button", { name: "An old chip" })).toBeNull();
    const chip = screen.getByRole("button", { name: "Start EX-3" });
    expect(chip.classList.contains("as-chip")).toBe(true);
    await userEvent.click(chip);
    expect(api.askLumi).toHaveBeenCalledWith("w", "Start EX-3", "the board");
  });
});

describe("a report opened from elsewhere", () => {
  function renderFocused(focusMessage: string | null, onFocused = vi.fn(), open = true) {
    const view = render(
      <Lumi
        workspace={workspace}
        context="the board"
        open={open}
        onToggle={() => {}}
        onActed={() => {}}
        onOpenSettings={() => {}}
        onOpenIssue={() => {}}
        onOpenArtifact={() => {}}
        onOpenRoutine={() => {}}
        focusMessage={focusMessage}
        onFocused={onFocused}
      />,
    );
    return { ...view, onFocused };
  }

  let scrolled: Element[] = [];
  beforeEach(() => {
    scrolled = [];
    Element.prototype.scrollIntoView = function scrollIntoView(this: Element) {
      scrolled.push(this);
    };
  });

  it("marks each of Lumi's messages with its id", async () => {
    const { container } = renderFocused(null);
    await reply(container);
    expect(container.querySelector('.as-m.bot[data-message-id="a"]')).not.toBeNull();
  });

  it("scrolls to the message and says it has", async () => {
    const { container, onFocused } = renderFocused("a");
    await reply(container);
    await vi.waitFor(() => expect(onFocused).toHaveBeenCalledTimes(1));
    expect(scrolled).toHaveLength(1);
    expect(scrolled[0].getAttribute("data-message-id")).toBe("a");
  });

  it("does nothing for a message that is not loaded", async () => {
    const { container, onFocused } = renderFocused("not-there");
    await reply(container);
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(onFocused).not.toHaveBeenCalled();
    expect(scrolled).toHaveLength(0);
  });

  it("waits for the panel to open", async () => {
    const onFocused = vi.fn();
    const { rerender, container } = renderFocused("a", onFocused, false);
    await vi.waitFor(() => expect(api.loadLumiMessages).toHaveBeenCalled());
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(onFocused).not.toHaveBeenCalled();
    rerender(
      <Lumi
        workspace={workspace}
        context="the board"
        open
        onToggle={() => {}}
        onActed={() => {}}
        onOpenSettings={() => {}}
        onOpenIssue={() => {}}
        onOpenArtifact={() => {}}
        onOpenRoutine={() => {}}
        focusMessage="a"
        onFocused={onFocused}
      />,
    );
    await reply(container);
    await vi.waitFor(() => expect(onFocused).toHaveBeenCalledTimes(1));
    expect(scrolled.map((node) => node.getAttribute("data-message-id"))).toEqual(["a"]);
  });
});

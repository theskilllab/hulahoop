import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import css from "../styles.css?raw";

const api = vi.hoisted(() => ({
  applyLumiProposal: vi.fn(),
  askLumi: vi.fn(),
  dismissLumiProposal: vi.fn(),
  loadLumiMessages: vi.fn(),
}));

vi.mock("../api", () => api);

import Lumi from "./Lumi";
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
};

function message(id: string, role: "user" | "lumi", body: string) {
  return {
    id,
    role,
    body,
    context: null,
    proposal: null,
    proposalState: null,
    createdAt: "2026-12-04T10:00:00Z",
    askedBy: null,
    reading: null as { issueId: string; key: string; title: string } | null,
    sources: [] as { issueId: string; key: string; title: string }[],
  };
}

function renderLumi(onOpenTask = vi.fn()) {
  const onOpenIssue = vi.fn();
  publishTaskLinks({ keys: ["HUL-3", "HUL-4"], open: onOpenTask });
  const { container } = render(
    <Lumi
      workspace={workspace}
      context="the board"
      open
      onToggle={() => {}}
      onApplied={() => {}}
      onOpenSettings={() => {}}
      onOpenIssue={onOpenIssue}
    />,
  );
  return { container, onOpenTask, onOpenIssue };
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

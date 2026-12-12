import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ loadTranscript: vi.fn() }));
vi.mock("../api", () => api);

import Transcript from "./Transcript";

beforeEach(() => {
  api.loadTranscript.mockResolvedValue({ entries: [], lastSeq: 0, live: false });
});

describe("Transcript header", () => {
  it("says which credential the run started with", async () => {
    render(
      <Transcript runId="r1" runStatus="succeeded" agentName="Builder" issueKey="HUL-12" credentialSource="Codex subscription" />,
    );
    await screen.findByText("This run left no transcript.");
    expect((document.querySelector(".tx-bar") as HTMLElement).textContent).toContain("Credential: Codex subscription");
  });

  it("leaves it out when the run did not record one", async () => {
    render(<Transcript runId="r1" runStatus="succeeded" agentName="Builder" issueKey="HUL-12" />);
    await screen.findByText("This run left no transcript.");
    expect(screen.queryByText(/Credential:/)).toBeNull();
  });
});

type Entry = {
  kind: string;
  text?: string;
  tool?: string | null;
  input?: string | null;
  output?: string | null;
  toolId?: string | null;
  isError?: boolean;
};

let seq = 0;

function entry(fields: Entry) {
  seq += 1;
  return { seq, text: "", tool: null, input: null, output: null, toolId: null, isError: false, ...fields };
}

const grepCall = () => entry({ kind: "tool_call", tool: "Grep", input: '{"pattern":"retry"}', toolId: "t1" });
const grepResult = (isError = false) =>
  entry({ kind: "tool_result", output: "src/retry.rs:12: fn retry_later()", toolId: "t1", isError });

function serve(entries: ReturnType<typeof entry>[], live: boolean) {
  api.loadTranscript.mockResolvedValue({ entries, lastSeq: entries.length, live });
}

function show(runStatus: string, issueKey = "EX-3") {
  return render(<Transcript runId="r1" runStatus={runStatus} agentName="Builder" issueKey={issueKey} />);
}

const now = () => (document.querySelector(".tx-bar .tx-now") as HTMLElement).textContent ?? "";
const rowsOf = () => Array.from(document.querySelectorAll<HTMLElement>("ol.tx-list > li.tx-e"));
const lastRow = () => rowsOf()[rowsOf().length - 1];
const toolRow = () => document.querySelector<HTMLElement>("li.tx-e.tx-tool")!;
const thinkingShown = () => screen.queryAllByText("Thinking…").length > 0 || document.querySelector(".tx-working") !== null;

describe("Transcript now line and last row", () => {
  it("names the running tool and its target while a call has no result, with no Thinking row", async () => {
    serve([grepCall()], true);
    show("running");
    await waitFor(() => expect(toolRow()).toBeTruthy());
    await waitFor(() => expect(now()).toContain("Running Grep: retry"));
    expect(now()).toContain("Builder");
    expect(document.querySelector(".tx-now .pulse")).not.toBeNull();
    expect(toolRow().textContent).toContain("Running…");
    expect(toolRow().querySelector(".tx-spin")).not.toBeNull();
    expect(document.querySelector(".tx-working")).toBeNull();
    expect(screen.queryByText("Thinking…")).toBeNull();
  });

  it("says Thinking… in the bar and as the last row once the tool has answered", async () => {
    serve([grepCall(), grepResult()], true);
    show("running");
    await waitFor(() => expect(document.querySelector(".tx-working")).not.toBeNull());
    expect(now()).toContain("Thinking…");
    expect(now()).not.toContain("Running");
    expect(lastRow().classList.contains("tx-working")).toBe(true);
    expect(lastRow().textContent).toContain("Thinking…");
    expect(lastRow().querySelector(".pulse")).not.toBeNull();
    expect(toolRow().textContent).toContain("Done");
    expect(toolRow().querySelector(".tx-spin")).toBeNull();
    expect(screen.queryByText(/Live — new lines appear/)).toBeNull();
  });

  it("says how an ended run ended, with no Thinking row, and a call left without result reads No result", async () => {
    serve([grepCall()], false);
    show("failed");
    await waitFor(() => expect(toolRow()).toBeTruthy());
    const bar = document.querySelector(".tx-bar") as HTMLElement;
    expect(bar.querySelector(".chip")?.textContent).toBe("Failed");
    expect(now()).toContain("Builder failed");
    expect(thinkingShown()).toBe(false);
    expect(toolRow().textContent).toContain("No result");
    expect(toolRow().querySelector(".tx-spin")).toBeNull();
  });

  it("tells a queued run is waiting to start, without Thinking…", async () => {
    serve([], true);
    show("queued");
    await screen.findByText("Waiting for the agent's first words…");
    expect(now()).toContain("Builder is waiting to start");
    expect(document.querySelector(".tx-now .pulse")).toBeNull();
    expect(thinkingShown()).toBe(false);
  });
});

describe("Transcript tool rows", () => {
  it("marks a failed call with Error, and opening it shows input then output", async () => {
    serve([grepCall(), grepResult(true)], false);
    show("succeeded");
    await waitFor(() => expect(toolRow()).toBeTruthy());
    const row = toolRow();
    expect(row.classList.contains("bad")).toBe(true);
    expect(row.textContent).toContain("Error");
    expect(row.querySelector("strong")?.textContent).toBe("Grep");
    expect(row.querySelector("code")?.textContent).toBe("retry");
    expect(screen.queryByText("src/retry.rs:12: fn retry_later()")).toBeNull();
    fireEvent.click(row.querySelector("button.tx-tl")!);
    const blocks = Array.from(row.querySelectorAll("pre")).map((pre) => pre.textContent);
    expect(blocks).toEqual(['{"pattern":"retry"}', "src/retry.rs:12: fn retry_later()"]);
  });

  it("draws each entry as an icon column and a content column", async () => {
    serve([entry({ kind: "text", text: "Looking at the queue." }), grepCall(), grepResult()], false);
    show("succeeded");
    await waitFor(() => expect(rowsOf().length).toBe(2));
    for (const row of rowsOf()) {
      expect(row.children[0].classList.contains("tx-i")).toBe(true);
      expect(row.children[1].classList.contains("tx-c")).toBe(true);
    }
  });
});

describe("Transcript Thinking and the expand button", () => {
  const thought = "Maybe the queue drops the retry when the lease expires.";

  it("keeps Thinking closed until its link is clicked", async () => {
    serve([entry({ kind: "thinking", text: thought })], false);
    show("succeeded");
    const link = await screen.findByRole("button", { name: "Thinking ▸" });
    expect(screen.queryByText(thought)).toBeNull();
    fireEvent.click(link);
    expect(screen.getByText(thought).classList.contains("tx-think")).toBe(true);
    expect(screen.getByRole("button", { name: "Thinking ▾" }).getAttribute("aria-expanded")).toBe("true");
  });

  it("opens Thinking and tool output with Expand tool output, which then reads Collapse tool output", async () => {
    serve([entry({ kind: "thinking", text: thought }), grepCall(), grepResult()], false);
    show("succeeded");
    await screen.findByRole("button", { name: "Thinking ▸" });
    const button = screen.getByRole("button", { name: "Expand tool output" });
    expect(button.getAttribute("aria-pressed")).toBe("false");
    expect(document.querySelector('.tx-bar input[type="checkbox"]')).toBeNull();
    fireEvent.click(button);
    expect(screen.getByText(thought)).toBeTruthy();
    expect(screen.getByText("src/retry.rs:12: fn retry_later()")).toBeTruthy();
    const pressed = screen.getByRole("button", { name: "Collapse tool output" });
    expect(pressed.getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(pressed);
    expect(screen.queryByText(thought)).toBeNull();
    expect(screen.getByRole("button", { name: "Expand tool output" }).getAttribute("aria-pressed")).toBe("false");
  });
});

describe("Transcript task prompt", () => {
  const long = ["Fix the **retry** queue.", ...Array.from({ length: 19 }, (_, i) => `Line ${i + 2} of the brief.`)].join("\n");

  it("is a grey bubble labelled with the task key, its text rendered as Markdown", async () => {
    serve([entry({ kind: "prompt", text: "Fix the **retry** queue.\nKeep the lease." })], false);
    show("succeeded");
    await waitFor(() => expect(document.querySelector("li.tx-e.tx-user")).not.toBeNull());
    const bubble = document.querySelector("li.tx-e.tx-user") as HTMLElement;
    expect(bubble.querySelector(".tx-l")?.textContent).toBe("Task prompt · EX-3");
    expect(bubble.querySelector(".tx-c strong")?.textContent).toBe("retry");
    expect(bubble.querySelector("details")).toBeNull();
    expect(bubble.querySelector(".tx-i .av")).toBeNull();
    expect(screen.queryByRole("button", { name: "Show all" })).toBeNull();
  });

  it("shows a long prompt's first lines with Show all, which Expand tool output leaves alone", async () => {
    serve([entry({ kind: "prompt", text: long })], false);
    show("succeeded");
    const more = await screen.findByRole("button", { name: "Show all" });
    expect(more.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(screen.getByRole("button", { name: "Expand tool output" }));
    expect(screen.getByRole("button", { name: "Show all" }).getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(screen.getByRole("button", { name: "Show all" }));
    const less = screen.getByRole("button", { name: "Show less" });
    expect(less.getAttribute("aria-expanded")).toBe("true");
  });
});

describe("Transcript counts and what is not here", () => {
  it("counts turns and tool calls as today", async () => {
    const calls = ["a", "b", "c"].map((id) => entry({ kind: "tool_call", tool: "Read", input: `{"path":"${id}.rs"}`, toolId: id }));
    serve([entry({ kind: "text", text: "First." }), ...calls, entry({ kind: "text", text: "Second." })], false);
    show("succeeded");
    await waitFor(() => expect(document.querySelector(".tx-bar .tx-cnt")?.textContent).toContain("2 turns · 3 tool calls"));
  });

  it("has no message box and no Pause or Send button", async () => {
    serve([grepCall()], true);
    show("running");
    await waitFor(() => expect(toolRow()).toBeTruthy());
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(screen.queryByRole("button", { name: /Pause/ })).toBeNull();
    expect(screen.queryByRole("button", { name: /Send/ })).toBeNull();
    expect(document.querySelector(".tx-head h2")).toBeNull();
  });

  it("draws error lines and the Run finished line in the same rows", async () => {
    serve([entry({ kind: "error", text: "The harness lost its connection." }), entry({ kind: "done", text: "" })], false);
    show("succeeded");
    const error = await screen.findByText("The harness lost its connection.");
    expect(error.closest("li.tx-e")).not.toBeNull();
    expect(screen.getByText("Run finished").closest("li.tx-e")).not.toBeNull();
  });
});

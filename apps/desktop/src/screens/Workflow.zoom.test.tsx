import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { WorkflowDoc, WorkflowSection } from "../api";

const api = vi.hoisted(() => ({
  loadWorkflow: vi.fn(),
  saveWorkflow: vi.fn(),
}));

vi.mock("../api", () => api);

import Workflow from "./Workflow";

const SOURCE = "# Workflows\n\n## Backlog\nUsers: human\nNext: To do - an issue is ready\n\n## To do\nUsers: human\n";

const section = (over: Partial<WorkflowSection>): WorkflowSection => ({
  status: "backlog",
  title: "Backlog",
  owner: "human",
  agent: null,
  users: ["human"],
  agents: [],
  anyAgent: false,
  next: null,
  nexts: [],
  transitions: [],
  when: null,
  body: "",
  ...over,
});

const DOC: WorkflowDoc = {
  source: SOURCE,
  updatedAt: null,
  errors: [],
  sections: [
    section({
      next: "todo",
      nexts: ["todo"],
      transitions: [{ to: "todo", title: "To do", when: "an issue is ready" }],
      when: "an issue is ready",
    }),
    section({ status: "todo", title: "To do" }),
  ],
};

beforeAll(() => {
  // ProseMirror measures the caret when the editor takes the focus; jsdom has no layout.
  const noRects = () => [] as unknown as DOMRectList;
  Range.prototype.getClientRects = noRects;
  Range.prototype.getBoundingClientRect = () => new DOMRect();
  Element.prototype.getClientRects = noRects;
});

/** Counts the observers the screen creates; jsdom has none of its own. */
const observed = vi.fn();

beforeEach(() => {
  api.loadWorkflow.mockResolvedValue(DOC);
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor() {
        observed();
      }
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
});

afterEach(() => {
  vi.unstubAllGlobals();
  localStorage.clear();
});

async function renderScreen() {
  render(<Workflow workspaceId="w1" agents={[]} appWorkflow={DOC} />);
  await screen.findByRole("img", { name: /Workflow diagram with 2 statuses/ });
  return screen.getByRole("group", { name: "Diagram zoom" });
}

describe("the Workflow screen's diagram zoom", () => {
  it("shows zoom out, 100% and zoom in, and no fit button", async () => {
    const group = await renderScreen();
    const buttons = within(group).getAllByRole("button");
    expect(buttons.map((button) => button.getAttribute("aria-label") ?? "")).toEqual([
      "Zoom out",
      expect.stringContaining("100%"),
      "Zoom in",
    ]);
    expect(buttons[1].textContent?.trim()).toBe("100%");
    expect(screen.queryByRole("button", { name: "Fit to the pane" })).toBeNull();
  });

  it("zooms with Cmd = while the source editor has the focus", async () => {
    localStorage.setItem("hulahoop.wf-editor", "source");
    const group = await renderScreen();
    const editor = document.querySelector<HTMLTextAreaElement>(".wf-edit textarea")!;
    editor.focus();
    expect(fireEvent.keyDown(editor, { key: "=", metaKey: true })).toBe(false);
    await waitFor(() => expect(within(group).getAllByRole("button")[1].textContent?.trim()).toBe("125%"));
    expect(editor.value).toBe(SOURCE);
  });

  it("zooms with Ctrl = while the formatted editor has the focus", async () => {
    const group = await renderScreen();
    const editor = await waitFor(() => {
      const found = document.querySelector<HTMLElement>(".wf-edit [contenteditable='true']");
      expect(found).toBeTruthy();
      return found!;
    });
    editor.focus();
    expect(fireEvent.keyDown(editor, { key: "=", ctrlKey: true })).toBe(false);
    await waitFor(() => expect(within(group).getAllByRole("button")[1].textContent?.trim()).toBe("125%"));
  });

  it("draws the diagram from its viewBox, with no fixed size or transform", async () => {
    await renderScreen();
    const svg = screen.getByRole("img", { name: /Workflow diagram/ });
    expect(svg.getAttribute("viewBox")).toMatch(/^0 0 \d+(\.\d+)? \d+(\.\d+)?$/);
    expect(svg.getAttribute("width")).toBeNull();
    expect(svg.getAttribute("height")).toBeNull();
    expect(svg.getAttribute("style")).toBeNull();
    expect(svg.closest(".wf-sizer")).toBeTruthy();
  });

  it("uses no ResizeObserver", async () => {
    await renderScreen();
    expect(observed).not.toHaveBeenCalled();
  });
});

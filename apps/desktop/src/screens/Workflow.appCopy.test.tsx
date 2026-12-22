/**
 * Workflow starts from App's copy (Done when 1 and 3): opening it with App's
 * workflow makes no `workflow` request and shows that document; a later copy
 * from App never replaces unsaved source; a save hands the saved document back.
 */
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { WorkflowDoc } from "../api";

const api = vi.hoisted(() => ({
  loadWorkflow: vi.fn(),
  saveWorkflow: vi.fn(),
}));

vi.mock("../api", () => api);

import Workflow from "./Workflow";

const doc = (source: string): WorkflowDoc => ({ source, updatedAt: null, errors: [], sections: [] });

const DOC = doc("# Workflows\n\n## Backlog\nUsers: human\n");
const NEWER = doc("# Workflows\n\n## Backlog\nUsers: human\n\n## Review\nUsers: human\n");
const TYPED = "# Workflows\n\n## Backlog\nUsers: human, reviewer\n";

const editor = () => document.querySelector<HTMLTextAreaElement>(".wf-edit textarea");

beforeAll(() => {
  // ProseMirror measures the caret when the editor takes the focus; jsdom has no layout.
  const noRects = () => [] as unknown as DOMRectList;
  Range.prototype.getClientRects = noRects;
  Range.prototype.getBoundingClientRect = () => new DOMRect();
  Element.prototype.getClientRects = noRects;
});

beforeEach(() => {
  api.loadWorkflow.mockReset();
  api.loadWorkflow.mockResolvedValue(doc("# Loaded by the screen\n"));
  api.saveWorkflow.mockReset();
  localStorage.setItem("hulahoop.wf-editor", "source");
  vi.stubGlobal(
    "ResizeObserver",
    class {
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

describe("Workflow with App's copy", () => {
  it("shows App's document and makes no workflow request", async () => {
    render(<Workflow workspaceId="w1" agents={[]} appWorkflow={DOC} />);
    await waitFor(() => expect(editor()?.value).toBe(DOC.source));
    await new Promise((done) => setTimeout(done, 50));
    expect(api.loadWorkflow).not.toHaveBeenCalled();
    expect(editor()?.value).toBe(DOC.source);
  });

  it("takes App's document when it arrives after the screen opened", async () => {
    const view = render(<Workflow workspaceId="w1" agents={[]} appWorkflow={null} />);
    view.rerender(<Workflow workspaceId="w1" agents={[]} appWorkflow={DOC} />);
    await waitFor(() => expect(editor()?.value).toBe(DOC.source));
    expect(api.loadWorkflow).not.toHaveBeenCalled();
  });

  it("keeps unsaved source when App sends a newer document", async () => {
    const view = render(<Workflow workspaceId="w1" agents={[]} appWorkflow={DOC} />);
    await waitFor(() => expect(editor()?.value).toBe(DOC.source));
    fireEvent.change(editor()!, { target: { value: TYPED } });
    await screen.findByText("Unsaved");
    view.rerender(<Workflow workspaceId="w1" agents={[]} appWorkflow={NEWER} />);
    await new Promise((done) => setTimeout(done, 50));
    expect(editor()?.value).toBe(TYPED);
    expect(screen.getByText("Unsaved")).toBeTruthy();
  });

  it("hands the saved document to onSaved", async () => {
    const saved = doc(TYPED);
    api.saveWorkflow.mockResolvedValue(saved);
    const onSaved = vi.fn();
    render(<Workflow workspaceId="w1" agents={[]} appWorkflow={DOC} onSaved={onSaved} />);
    await waitFor(() => expect(editor()?.value).toBe(DOC.source));
    fireEvent.change(editor()!, { target: { value: TYPED } });
    fireEvent.click(await screen.findByRole("button", { name: /^Save/ }));
    await waitFor(() => expect(onSaved).toHaveBeenCalledWith(saved));
    expect(api.saveWorkflow).toHaveBeenCalledWith("w1", TYPED);
  });
});

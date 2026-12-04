import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { Agent, IssueSummary, Milestone, Project } from "../api";

const api = vi.hoisted(() => ({ createIssue: vi.fn(), uploadArtifact: vi.fn() }));

vi.mock("../api", async (importOriginal) => ({ ...(await importOriginal<typeof import("../api")>()), ...api }));

import NewTaskDialog, { type NewTaskDraft } from "./NewTaskDialog";

// jsdom has <dialog> but not its modal methods.
beforeAll(() => {
  HTMLDialogElement.prototype.showModal = function showModal(this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
  HTMLDialogElement.prototype.close = function close(this: HTMLDialogElement) {
    this.removeAttribute("open");
  };
  // ProseMirror measures the caret when text is typed; jsdom has no layout.
  const noRects = () => [] as unknown as DOMRectList;
  Range.prototype.getClientRects = noRects;
  Range.prototype.getBoundingClientRect = () => new DOMRect();
  Element.prototype.getClientRects = noRects;
  document.elementFromPoint = () => null;
});

const projects: Project[] = [
  { id: "p1", name: "Balance", prefix: "BAL", color: "#2f7ad8", repos: [] },
  { id: "p2", name: "Hulahoop", prefix: "HUL", color: "#2f7ad8", repos: [] },
] as unknown as Project[];
const milestones = [{ id: "m1", projectId: "p2", title: "0.2.0", status: "open" }] as unknown as Milestone[];
const agents = ["Ada", "Bea", "Cyd", "Dov", "Eli"].map((name) => ({ id: `a-${name}`, name }) as unknown as Agent);

function setup(draft: NewTaskDraft | null = null) {
  const onCreated = vi.fn();
  const onClose = vi.fn();
  const onDraft = vi.fn();
  const view = render(
    <NewTaskDialog
      workspaceId="w1"
      projects={projects}
      agents={agents}
      milestones={milestones}
      defaultProjectId="p1"
      draft={draft}
      onDraft={onDraft}
      onCreated={onCreated}
      onClose={onClose}
    />,
  );
  return { onCreated, onClose, onDraft, view };
}

const editor = () => document.querySelector("[contenteditable]") as HTMLElement;

beforeEach(() => {
  api.createIssue.mockReset();
  api.createIssue.mockResolvedValue({ id: "i1", key: "BAL-1", projectId: "p1" });
  api.uploadArtifact.mockReset();
  api.uploadArtifact.mockResolvedValue({});
});

describe("NewTaskDialog dropdowns", () => {
  it("has no native select", () => {
    setup();
    expect(document.querySelector("select")).toBeNull();
    for (const name of ["Project", "Priority", "Milestone", "Assign to"]) {
      expect(screen.getByRole("button", { name })).toBeTruthy();
    }
  });

  it("opens the popover with a check on the current priority", async () => {
    setup();
    await userEvent.click(screen.getByRole("button", { name: "Priority" }));
    expect(document.querySelector(".sel-pop")).not.toBeNull();
    const current = screen.getAllByRole("option").filter((option) => option.getAttribute("aria-selected") === "true");
    expect(current).toHaveLength(1);
    expect(current[0].textContent).toMatch(/medium/i);
  });

  it("Assign to has no search row; typing a letter jumps, Enter picks, and Create sends that assignee", async () => {
    const { onCreated } = setup();
    // The editor takes focus when it mounts; let it, so it cannot steal the popover's keys.
    await vi.waitFor(() => expect(document.activeElement).toBe(editor()));
    await userEvent.click(screen.getByRole("button", { name: "Assign to" }));
    expect(screen.queryByRole("textbox", { name: "Search Assign to" })).toBeNull();
    await userEvent.keyboard("c{Enter}");
    expect(document.querySelector(".sel-pop")).toBeNull();
    expect(screen.getByRole("button", { name: "Assign to" }).textContent).toContain("Cyd");

    await userEvent.type(document.querySelector("[contenteditable]") as HTMLElement, "Do the thing");
    await userEvent.click(screen.getByRole("button", { name: "Create" }));
    await vi.waitFor(() => expect(onCreated).toHaveBeenCalled());
    expect(api.createIssue).toHaveBeenCalledWith(expect.objectContaining({ assigneeType: "agent", assigneeId: "a-Cyd" }));
  });

  it("closes only the popover on Escape and returns focus to the control", async () => {
    const { onClose } = setup();
    // The editor takes focus when it mounts; let it, so it cannot take it back later.
    await vi.waitFor(() => expect(document.activeElement).toBe(document.querySelector("[contenteditable]")));
    const trigger = screen.getByRole("button", { name: "Assign to" });
    await userEvent.click(trigger);
    await userEvent.keyboard("{Escape}");
    expect(document.querySelector(".sel-pop")).toBeNull();
    expect(document.activeElement).toBe(trigger);
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.getByRole("dialog")).toBeTruthy();
  });
});

/** Fill the sheet: text, one file, project HUL, priority High, milestone 0.2.0, assignee Cyd. */
async function fill() {
  await userEvent.type(editor(), "Keep me");
  const file = new File(["x"], "notes.txt", { type: "text/plain" });
  await userEvent.upload(document.querySelector('input[type="file"]') as HTMLInputElement, file);
  await userEvent.click(screen.getByRole("button", { name: "Project" }));
  await userEvent.click(screen.getByRole("option", { name: /HUL · Hulahoop/ }));
  await userEvent.click(screen.getByRole("button", { name: "Priority" }));
  await userEvent.click(screen.getByRole("option", { name: /High/ }));
  await userEvent.click(screen.getByRole("button", { name: "Milestone" }));
  await userEvent.click(screen.getByRole("option", { name: /0\.2\.0/ }));
  await userEvent.click(screen.getByRole("button", { name: "Assign to" }));
  await userEvent.click(screen.getByRole("option", { name: /Cyd/ }));
  return file;
}

const filledDraft = (file: File) =>
  expect.objectContaining({
    text: expect.stringContaining("Keep me"),
    files: [file],
    projectId: "p2",
    priority: "high",
    milestoneId: "m1",
    assignee: "agent:a-Cyd",
    pending: null,
  });

const dismissals: [string, () => Promise<void> | void][] = [
  ["Escape", () => void fireEvent(screen.getByRole("dialog"), new Event("cancel", { cancelable: true }))],
  ["Cancel", () => userEvent.click(screen.getByRole("button", { name: "Cancel" }))],
  ["the Close button", () => userEvent.click(screen.getByRole("button", { name: "Close" }))],
  [
    "a backdrop click",
    () => {
      const dialog = screen.getByRole("dialog");
      fireEvent.mouseDown(dialog);
      fireEvent.mouseUp(dialog);
      fireEvent.click(dialog);
    },
  ],
];

describe("NewTaskDialog draft", () => {
  for (const [how, dismiss] of dismissals) {
    it(`${how} closes a sheet with text without asking, and keeps the draft`, async () => {
      const confirm = vi.spyOn(window, "confirm").mockReturnValue(false);
      const { onClose, onDraft } = setup();
      const file = await fill();
      await dismiss();
      expect(confirm).not.toHaveBeenCalled();
      expect(onClose).toHaveBeenCalledTimes(1);
      expect(onDraft).toHaveBeenLastCalledWith(filledDraft(file));
    });
  }

  it("an empty sheet dismissed drops the draft", async () => {
    const { onClose, onDraft } = setup();
    await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onDraft).toHaveBeenLastCalledWith(null);
  });

  it("reopened with a draft, shows its text, files and choices again", async () => {
    const file = new File(["x"], "notes.txt", { type: "text/plain" });
    const { onCreated } = setup({ text: "Keep me", files: [file], projectId: "p2", priority: "high", assignee: "agent:a-Cyd", milestoneId: "m1", pending: null });
    await vi.waitFor(() => expect(editor().textContent).toContain("Keep me"));
    expect(screen.getByRole("list", { name: "Files to attach" }).textContent).toContain("notes.txt");
    expect(screen.getByRole("button", { name: "Project" }).textContent).toContain("HUL · Hulahoop");
    expect(screen.getByRole("button", { name: "Priority" }).textContent).toMatch(/High/);
    expect(screen.getByRole("button", { name: "Milestone" }).textContent).toContain("0.2.0");
    expect(screen.getByRole("button", { name: "Assign to" }).textContent).toContain("Cyd");

    await userEvent.click(screen.getByRole("button", { name: "Create" }));
    await vi.waitFor(() => expect(onCreated).toHaveBeenCalled());
    expect(api.createIssue).toHaveBeenCalledWith(
      expect.objectContaining({ projectId: "p2", priority: "high", milestoneId: "m1", assigneeType: "agent", assigneeId: "a-Cyd", title: "Keep me" }),
    );
    expect(api.uploadArtifact).toHaveBeenCalledWith(expect.objectContaining({ file }));
  });

  it("a draft whose project is gone falls back to the default project", () => {
    setup({ text: "x", files: [], projectId: "deleted", priority: "medium", assignee: "", milestoneId: "", pending: null });
    expect(screen.getByRole("button", { name: "Project" }).textContent).toContain("BAL · Balance");
  });

  it("a draft with a pending task resumes it instead of filing the task twice", async () => {
    const pending = { id: "i9", key: "BAL-9", projectId: "p1" } as unknown as IssueSummary;
    const file = new File(["x"], "left.txt", { type: "text/plain" });
    const { onCreated } = setup({ text: "Again", files: [file], projectId: "p1", priority: "medium", assignee: "", milestoneId: "", pending });
    await userEvent.click(screen.getByRole("button", { name: "Create" }));
    await vi.waitFor(() => expect(onCreated).toHaveBeenCalledWith(pending));
    expect(api.createIssue).not.toHaveBeenCalled();
    expect(api.uploadArtifact).toHaveBeenCalledWith(expect.objectContaining({ issueId: "i9", file }));
  });

  it("dismissing after a failed upload keeps the created task in the draft", async () => {
    api.uploadArtifact.mockRejectedValueOnce(new Error("disk full"));
    const { onDraft } = setup();
    await userEvent.type(editor(), "Upload me");
    await userEvent.upload(document.querySelector('input[type="file"]') as HTMLInputElement, new File(["x"], "a.txt"));
    await userEvent.click(screen.getByRole("button", { name: "Create" }));
    await screen.findByRole("alert");
    await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(onDraft).toHaveBeenLastCalledWith(expect.objectContaining({ pending: expect.objectContaining({ id: "i1" }) }));
  });

  it("a successful Create drops the draft", async () => {
    const { onCreated, onDraft, onClose } = setup();
    await userEvent.type(editor(), "Ship it");
    await userEvent.click(screen.getByRole("button", { name: "Create" }));
    await vi.waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(onCreated).toHaveBeenCalled();
    expect(onDraft).toHaveBeenLastCalledWith(null);
  });

  it("Create and add another drops the draft", async () => {
    const { onCreated, onDraft, onClose } = setup();
    await userEvent.type(editor(), "One of many");
    await userEvent.click(screen.getByRole("button", { name: "Create and add another" }));
    await vi.waitFor(() => expect(onCreated).toHaveBeenCalled());
    await vi.waitFor(() => expect(onDraft).toHaveBeenLastCalledWith(null));
    expect(onClose).not.toHaveBeenCalled();
  });

  it("refuses to close while a create is in flight", async () => {
    let finish: (value: unknown) => void = () => {};
    api.createIssue.mockReturnValue(new Promise((resolve) => (finish = resolve)));
    const { onClose, onDraft } = setup();
    await userEvent.type(editor(), "Slow");
    await userEvent.click(screen.getByRole("button", { name: "Create" }));
    await screen.findByText("Creating…");
    fireEvent(screen.getByRole("dialog"), new Event("cancel", { cancelable: true }));
    const dialog = screen.getByRole("dialog");
    fireEvent.mouseDown(dialog);
    fireEvent.mouseUp(dialog);
    fireEvent.click(dialog);
    expect(onClose).not.toHaveBeenCalled();
    expect(onDraft).not.toHaveBeenCalled();
    finish({ id: "i1", key: "BAL-1", projectId: "p1" });
    await vi.waitFor(() => expect(onClose).toHaveBeenCalled());
  });
});

// HUL: a task's first turn chooses its repository, so the dialog sends none.
describe("NewTaskDialog sends no repository", () => {
  it("files a task in a project with two repositories without naming one", async () => {
    const withRepos = [
      { id: "p1", name: "Balance", prefix: "BAL", color: "#2f7ad8", repos: [{ id: "r-api", name: "api" }, { id: "r-web", name: "web" }] },
    ] as unknown as Project[];
    const onCreated = vi.fn();
    render(
      <NewTaskDialog
        workspaceId="w1"
        projects={withRepos}
        agents={agents}
        milestones={milestones}
        defaultProjectId="p1"
        draft={null}
        onDraft={vi.fn()}
        onCreated={onCreated}
        onClose={vi.fn()}
      />,
    );
    await userEvent.type(editor(), "Fix the web login page");
    await userEvent.click(screen.getByRole("button", { name: "Create" }));
    await vi.waitFor(() => expect(onCreated).toHaveBeenCalled());
    expect(api.createIssue).toHaveBeenCalledWith(expect.objectContaining({ projectId: "p1" }));
    const sent = api.createIssue.mock.calls[0][0] as Record<string, unknown>;
    expect(sent).not.toHaveProperty("repoId");
  });
});

// The prototype's sheet shows the editor and the selects, no derived title line.
describe("NewTaskDialog shows no title preview", () => {
  it("typing a title adds no 'Title:' line to the sheet", async () => {
    setup();
    await userEvent.type(editor(), "Fix the inbox gutter");
    expect(screen.getByRole("dialog").textContent).not.toContain("Title:");
    expect(document.querySelector(".new-task-preview")).toBeNull();
  });
});

// ProseMirror marks every Escape inside the editor as handled, so the web view raises no
// `cancel` and the sheet must close on the key itself. ProseMirror reads `keyCode`; without
// 27 the event is not the one a real key press sends.
const realEscape = { key: "Escape", code: "Escape", keyCode: 27 };

describe("NewTaskDialog closes on an Escape key press", () => {
  it("an Escape keydown on the editor closes the sheet once and keeps the draft", async () => {
    const { onClose, onDraft } = setup();
    await vi.waitFor(() => expect(document.activeElement).toBe(editor()));
    await userEvent.type(editor(), "Keep me");
    const seen: boolean[] = [];
    editor().parentElement?.addEventListener("keydown", (event) => seen.push(event.defaultPrevented));
    fireEvent.keyDown(editor(), realEscape);
    expect(seen).toEqual([true]);
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onDraft).toHaveBeenCalledTimes(1);
    expect(onDraft).toHaveBeenCalledWith(expect.objectContaining({ text: expect.stringContaining("Keep me") }));
  });

  it("an Escape keydown on the empty editor closes the sheet and hands back no draft", async () => {
    const { onClose, onDraft } = setup();
    await vi.waitFor(() => expect(document.activeElement).toBe(editor()));
    fireEvent.keyDown(editor(), realEscape);
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onDraft).toHaveBeenCalledTimes(1);
    expect(onDraft).toHaveBeenCalledWith(null);
  });

  it("an Escape keydown on a button in the sheet closes it and keeps the draft", async () => {
    const { onClose, onDraft } = setup();
    await userEvent.type(editor(), "Keep me too");
    const cancel = screen.getByRole("button", { name: "Cancel" });
    cancel.focus();
    fireEvent.keyDown(cancel, realEscape);
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onDraft).toHaveBeenCalledWith(expect.objectContaining({ text: expect.stringContaining("Keep me too") }));
  });

  it("an Escape keydown during IME composition does not close the sheet", async () => {
    const { onClose } = setup();
    await vi.waitFor(() => expect(document.activeElement).toBe(editor()));
    fireEvent.keyDown(editor(), { ...realEscape, isComposing: true });
    expect(onClose).not.toHaveBeenCalled();
  });

  it("an Escape keydown while a create is in flight does not close the sheet", async () => {
    let finish: (value: unknown) => void = () => {};
    api.createIssue.mockReturnValue(new Promise((resolve) => (finish = resolve)));
    const { onClose, onDraft } = setup();
    await userEvent.type(editor(), "Slow");
    await userEvent.click(screen.getByRole("button", { name: "Create" }));
    await screen.findByText("Creating…");
    fireEvent.keyDown(editor(), realEscape);
    expect(onClose).not.toHaveBeenCalled();
    expect(onDraft).not.toHaveBeenCalled();
    finish({ id: "i1", key: "BAL-1", projectId: "p1" });
    await vi.waitFor(() => expect(onClose).toHaveBeenCalled());
  });

  it("a ⌘↵ the editor already handled is not submitted twice", async () => {
    setup();
    await userEvent.type(editor(), "Once only");
    const enter = new KeyboardEvent("keydown", { key: "Enter", metaKey: true, bubbles: true, cancelable: true });
    enter.preventDefault();
    fireEvent(screen.getByRole("button", { name: "Cancel" }), enter);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(api.createIssue).not.toHaveBeenCalled();
  });
});

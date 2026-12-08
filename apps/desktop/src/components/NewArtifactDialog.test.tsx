import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { IssueSummary, Milestone, Project } from "../api";

const api = vi.hoisted(() => ({ gql: vi.fn(), createArtifact: vi.fn() }));
vi.mock("../api", async (importOriginal) => ({ ...(await importOriginal<typeof import("../api")>()), ...api }));

import { PartialArtifactError } from "../api";
import NewArtifactDialog from "./NewArtifactDialog";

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

const projects = [{ id: "p1", name: "Balance", prefix: "BAL", color: "#2f7ad8", repos: [] }] as Project[];
const milestones = [
  { id: "m1", projectId: "p1", title: "Beta launch", body: "", status: "open", targetDate: null, createdAt: "" },
] as Milestone[];
const issues = [{ id: "i1", key: "BAL-1", title: "Fix login", projectId: "p1" }] as unknown as IssueSummary[];

function setup(preset?: { issueId?: string; milestoneId?: string }) {
  const onCreated = vi.fn();
  const onClose = vi.fn();
  const onToast = vi.fn();
  render(
    <NewArtifactDialog
      workspaceId="w1"
      projects={projects}
      milestones={milestones}
      issues={issues}
      preset={preset}
      onCreated={onCreated}
      onClose={onClose}
      onToast={onToast}
    />,
  );
  return { onCreated, onClose, onToast };
}

const contentEditor = () => screen.getByRole("textbox", { name: "Content" });

const file = (name: string, bytes = 5) => new File([new Uint8Array(bytes)], name, { type: "text/plain" });
const drop = (files: File[]) =>
  fireEvent.drop(screen.getByRole("dialog", { name: "New artifact" }), {
    dataTransfer: { files, types: ["Files"] },
  });

beforeEach(() => {
  api.createArtifact.mockResolvedValue({ id: "a1", title: "x" });
});

describe("NewArtifactDialog", () => {
  it("lays out the prototype fields and autofocuses the title", () => {
    setup();
    const dialog = screen.getByRole("dialog", { name: "New artifact" });
    expect(screen.getByLabelText(/^Title/)).toBeTruthy();
    expect(document.activeElement).toBe(screen.getByLabelText(/^Title/));
    expect(screen.getByRole("button", { name: /Type/ }).textContent).toContain("Plan");
    expect(screen.getByRole("button", { name: /Belongs to/ })).toBeTruthy();
    expect(dialog.querySelector("textarea")).toBeNull();
    expect(contentEditor().getAttribute("contenteditable")).toBe("true");
    expect(screen.getByText("Content (optional)")).toBeTruthy();
    expect(dialog.querySelector("select")).toBeNull();
    expect(screen.queryByRole("button", { name: /attach/i })).toBeNull();
    expect(screen.getByRole("button", { name: "Cancel" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Create artifact" })).toBeTruthy();
  });

  it("offers tasks and milestones in one Belongs to list", async () => {
    setup();
    await userEvent.click(screen.getByRole("button", { name: /Belongs to/ }));
    const pop = document.querySelector(".sel-pop") as HTMLElement;
    expect(pop.closest("dialog")).toBeTruthy();
    expect(within(pop).getByText("Tasks")).toBeTruthy();
    expect(within(pop).getByText("Milestones")).toBeTruthy();
    expect(within(pop).getByRole("option", { name: "BAL-1 · Fix login" })).toBeTruthy();
    expect(within(pop).getByRole("option", { name: /Beta launch/ })).toBeTruthy();
  });

  it("presets Belongs to", () => {
    setup({ issueId: "i1" });
    expect(screen.getByRole("button", { name: /Belongs to/ }).textContent).toContain("BAL-1 · Fix login");
  });

  it("requires a title or a file, with aria-invalid and the prototype message", async () => {
    const { onCreated } = setup({ issueId: "i1" });
    await userEvent.click(screen.getByRole("button", { name: "Create artifact" }));
    expect(screen.getByText("Give the artifact a title, or attach a file.")).toBeTruthy();
    expect(screen.getByLabelText(/^Title/).getAttribute("aria-invalid")).toBe("true");
    expect(api.createArtifact).not.toHaveBeenCalled();
    expect(onCreated).not.toHaveBeenCalled();
  });

  it("submits with Enter in the title, using the plan template when content is empty", async () => {
    const { onCreated, onToast } = setup({ issueId: "i1" });
    await userEvent.type(screen.getByLabelText(/^Title/), "Login plan{Enter}");
    await waitFor(() => expect(api.createArtifact).toHaveBeenCalled());
    const input = api.createArtifact.mock.calls[0][0];
    expect(input).toMatchObject({ workspaceId: "w1", title: "Login plan", type: "plan", issueId: "i1", milestoneId: null });
    expect(input.content).toBe("## Goal\n\n## Steps\n\n## Risks\n");
    await waitFor(() => expect(onCreated).toHaveBeenCalled());
    expect(onToast).toHaveBeenCalledWith("Saved to Artifacts, BAL-1", expect.anything());
  });

  it("names the milestone in the toast", async () => {
    const { onToast } = setup({ milestoneId: "m1" });
    await userEvent.type(screen.getByLabelText(/^Title/), "Notes{Enter}");
    await waitFor(() => expect(onToast).toHaveBeenCalled());
    expect(onToast.mock.calls[0][0]).toBe("Saved to Artifacts, Beta launch");
  });

  it("a dropped file switches an empty Plan to File and becomes the title", async () => {
    setup({ issueId: "i1" });
    drop([file("spec-v2.pdf")]);
    expect(screen.getByText("spec-v2.pdf")).toBeTruthy();
    expect(screen.getByRole("button", { name: /Type/ }).textContent).toContain("File");
    await userEvent.click(screen.getByRole("button", { name: "Create artifact" }));
    await waitFor(() => expect(api.createArtifact).toHaveBeenCalled());
    const input = api.createArtifact.mock.calls[0][0];
    expect(input.title).toBe("spec-v2");
    expect(input.type).toBe("file");
    expect(input.files).toHaveLength(1);
  });

  it("keeps Type when the plan already has content, and lets a file be removed", async () => {
    setup({ issueId: "i1" });
    await userEvent.type(contentEditor(), "hello");
    drop([file("a.txt")]);
    expect(screen.getByRole("button", { name: /Type/ }).textContent).toContain("Plan");
    await userEvent.click(screen.getByRole("button", { name: /remove a\.txt/i }));
    expect(screen.queryByText("a.txt")).toBeNull();
  });

  it("refuses a dropped file over 25 MB inside the dialog, naming the file and the limit", () => {
    const { onToast } = setup({ issueId: "i1" });
    drop([file("huge.bin", 25 * 1024 * 1024 + 1)]);
    const alert = within(screen.getByRole("dialog", { name: "New artifact" })).getByRole("alert");
    expect(alert.textContent).toBe("huge.bin is over the 25 MB limit and was not added.");
    expect(onToast).not.toHaveBeenCalled();
    expect(screen.queryByRole("list", { name: "Files to attach" })).toBeNull();
  });

  it("names every refused file in one alert", () => {
    setup({ issueId: "i1" });
    drop([file("a.bin", 25 * 1024 * 1024 + 1), file("b.bin", 25 * 1024 * 1024 + 1), file("ok.txt")]);
    expect(screen.getByRole("alert").textContent).toBe("a.bin, b.bin are over the 25 MB limit and were not added.");
    expect(within(screen.getByRole("list", { name: "Files to attach" })).getByText("ok.txt")).toBeTruthy();
  });

  it("highlights the dialog while a file is over it", () => {
    setup();
    const dialog = screen.getByRole("dialog", { name: "New artifact" });
    fireEvent.dragOver(dialog, { dataTransfer: { types: ["Files"] } });
    expect(dialog.classList.contains("drop")).toBe(true);
    fireEvent.dragLeave(dialog, { dataTransfer: { types: ["Files"] } });
    expect(dialog.classList.contains("drop")).toBe(false);
  });

  it("opens the artifact instead of creating a second one when a file upload fails", async () => {
    const created = { id: "a1", title: "x" };
    api.createArtifact.mockRejectedValue(new PartialArtifactError(created as never, new Error("disk full")));
    const { onCreated, onClose, onToast } = setup({ issueId: "i1" });
    await userEvent.type(screen.getByLabelText(/^Title/), "Spec");
    await userEvent.click(screen.getByRole("button", { name: "Create artifact" }));
    await waitFor(() => expect(onCreated).toHaveBeenCalledWith(created));
    expect(onToast).toHaveBeenCalledWith(expect.stringContaining("disk full"), true);
    expect(onClose).toHaveBeenCalled();
  });

  it("Cancel and Escape close without saving", async () => {
    const { onClose, onCreated } = setup();
    await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(onClose).toHaveBeenCalledTimes(1);
    fireEvent(screen.getByRole("dialog", { name: "New artifact" }), new Event("cancel", { cancelable: true }));
    expect(onClose).toHaveBeenCalledTimes(2);
    expect(api.createArtifact).not.toHaveBeenCalled();
    expect(onCreated).not.toHaveBeenCalled();
  });
});

// The Content field is the WYSIWYG markdown editor New task uses; it still saves markdown.
describe("NewArtifactDialog content editor", () => {
  it("formats typed markdown in the editor and saves it as markdown", async () => {
    setup({ issueId: "i1" });
    await userEvent.type(screen.getByLabelText(/^Title/), "Release plan");
    await userEvent.type(contentEditor(), "## Goal{Enter}Ship it");
    await vi.waitFor(() => expect(contentEditor().querySelector("h2")?.textContent).toBe("Goal"));
    await userEvent.click(screen.getByRole("button", { name: "Create artifact" }));
    await waitFor(() => expect(api.createArtifact).toHaveBeenCalledTimes(1));
    const input = api.createArtifact.mock.calls[0][0];
    expect(input.type).toBe("plan");
    expect(input.content.startsWith("## Goal")).toBe(true);
    expect(input.content).toContain("Ship it");
  });

  it("a file dropped on the editor itself is added to Files to attach", () => {
    setup({ issueId: "i1" });
    fireEvent.drop(contentEditor(), { dataTransfer: { files: [file("dropped.txt")], types: ["Files"] } });
    const list = screen.getByRole("list", { name: "Files to attach" });
    expect(within(list).getByText("dropped.txt")).toBeTruthy();
  });

  // ProseMirror reads keyCode, and only with 27 does it preventDefault the Escape, as in the app.
  it("an Escape keydown on the editor closes the dialog once without saving", async () => {
    const { onClose, onCreated } = setup({ issueId: "i1" });
    await userEvent.type(contentEditor(), "Draft");
    fireEvent.keyDown(contentEditor(), { key: "Escape", code: "Escape", keyCode: 27 });
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(api.createArtifact).not.toHaveBeenCalled();
    expect(onCreated).not.toHaveBeenCalled();
  });

  it("Escape with a Select popover open closes only the popover", async () => {
    const { onClose } = setup({ issueId: "i1" });
    await userEvent.click(screen.getByRole("button", { name: /Belongs to/ }));
    expect(document.querySelector(".sel-pop")).not.toBeNull();
    await userEvent.keyboard("{Escape}");
    expect(document.querySelector(".sel-pop")).toBeNull();
    expect(onClose).not.toHaveBeenCalled();
  });

  it("⌘↵ in the editor creates the artifact once", async () => {
    setup({ issueId: "i1" });
    await userEvent.type(screen.getByLabelText(/^Title/), "Notes");
    await userEvent.type(contentEditor(), "Body");
    fireEvent.keyDown(contentEditor(), { key: "Enter", code: "Enter", keyCode: 13, metaKey: true });
    await waitFor(() => expect(api.createArtifact).toHaveBeenCalledTimes(1));
    expect(api.createArtifact.mock.calls[0][0]).toMatchObject({ title: "Notes", content: expect.stringContaining("Body") });
  });
});

describe("NewArtifactDialog Choose files", () => {
  const picker = () => screen.getByRole("dialog", { name: "New artifact" }).querySelector('input[type="file"]') as HTMLInputElement;

  it("offers Choose files beside drag and drop, with a hidden multiple file input", () => {
    setup();
    expect(screen.getByRole("button", { name: "Choose files" })).toBeTruthy();
    expect(picker()).not.toBeNull();
    expect(picker().multiple).toBe(true);
    expect(picker().hidden).toBe(true);
  });

  it("Choose files opens the file input", async () => {
    setup();
    const click = vi.spyOn(picker(), "click");
    await userEvent.click(screen.getByRole("button", { name: "Choose files" }));
    expect(click).toHaveBeenCalled();
  });

  it("a chosen file is listed and sent with the artifact to the preset milestone", async () => {
    const { onCreated } = setup({ milestoneId: "m1" });
    await userEvent.upload(picker(), file("prototype.zip"));
    const list = screen.getByRole("list", { name: "Files to attach" });
    expect(within(list).getByText("prototype.zip")).toBeTruthy();
    expect(screen.getByRole("button", { name: /Type/ }).textContent).toContain("File");
    await userEvent.click(screen.getByRole("button", { name: "Create artifact" }));
    await waitFor(() => expect(api.createArtifact).toHaveBeenCalledTimes(1));
    const input = api.createArtifact.mock.calls[0][0];
    expect(input).toMatchObject({ title: "prototype", type: "file", milestoneId: "m1", issueId: null });
    expect(input.files.map((entry: File) => entry.name)).toEqual(["prototype.zip"]);
    await waitFor(() => expect(onCreated).toHaveBeenCalled());
  });

  it("the same file chosen twice in a row is added twice", async () => {
    setup({ milestoneId: "m1" });
    const same = file("notes.txt");
    await userEvent.upload(picker(), same);
    expect(picker().value).toBe("");
    await userEvent.upload(picker(), same);
    const list = screen.getByRole("list", { name: "Files to attach" });
    expect(within(list).getAllByText("notes.txt")).toHaveLength(2);
  });

  it("a chosen file over 25 MB is refused inside the dialog, not by a toast", async () => {
    const { onToast } = setup({ milestoneId: "m1" });
    await userEvent.upload(picker(), file("huge.bin", 25 * 1024 * 1024 + 1));
    expect(screen.getByRole("alert").textContent).toBe("huge.bin is over the 25 MB limit and was not added.");
    expect(onToast).not.toHaveBeenCalled();
    expect(screen.queryByRole("list", { name: "Files to attach" })).toBeNull();
  });

  it("a later accepted file clears the refusal", async () => {
    setup({ milestoneId: "m1" });
    await userEvent.upload(picker(), file("huge.bin", 25 * 1024 * 1024 + 1));
    expect(screen.getByRole("alert")).toBeTruthy();
    await userEvent.upload(picker(), file("small.txt"));
    expect(screen.queryByRole("alert")).toBeNull();
    expect(within(screen.getByRole("list", { name: "Files to attach" })).getByText("small.txt")).toBeTruthy();
  });
});

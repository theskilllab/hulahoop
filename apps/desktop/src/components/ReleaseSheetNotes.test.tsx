import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { Repo } from "../api";
import { announce } from "../changes";
import type { NotesWriting, Release, ReleasePreview } from "../releaseApi";

// When the sheet asks for written notes, and what it does with them: it asks
// on open (new release or saved draft) and once after a burst of ticks, never
// while the person has touched the notes; a change to release_writings while
// writing asks the preview again; Replace writes again and saves the notes
// back to the server (blank, on a draft that stored them).

const api = vi.hoisted(() => ({
  previewRelease: vi.fn(),
  release: vi.fn(),
  saveReleaseDraft: vi.fn(),
  deleteReleaseDraft: vi.fn(),
  milestoneReleases: vi.fn(),
  issueRelease: vi.fn(),
  writeReleaseNotes: vi.fn(),
  releaseCi: vi.fn(),
}));

vi.mock("../releaseApi", async (importOriginal) => ({ ...(await importOriginal<typeof import("../releaseApi")>()), ...api }));

vi.mock("./prose", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./prose")>()),
  RichText: ({ value, onChange, editable }: { value: string; onChange: (markdown: string) => void; editable?: boolean }) => (
    <textarea data-testid="notes" value={value} disabled={editable === false} onChange={(event) => onChange(event.target.value)} />
  ),
}));

import ReleaseSheet from "./ReleaseSheet";

beforeAll(() => {
  HTMLDialogElement.prototype.showModal = function showModal(this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
  HTMLDialogElement.prototype.close = function close(this: HTMLDialogElement) {
    this.removeAttribute("open");
  };
});

const repos = [{ id: "repo-a", name: "app", baseBookmark: "main" } as unknown as Repo];
const tasks = [
  { issueId: "i3", key: "EX-3", title: "Sort the inbox by age", status: "done", prNumber: null },
  { issueId: "i4", key: "EX-4", title: "Keep the last filter", status: "done", prNumber: null },
];
const PLAIN = "- Sort the inbox by age\n- Keep the last filter";
const WRITTEN = "The inbox sorts by age now.";

const writing = (state: NotesWriting["state"]): NotesWriting => ({ state, written: state === "ready", reason: null, taskCount: 2 });
const preview = (notes: string, state: NotesWriting["state"]): ReleasePreview => ({ version: "v1.2.4", target: "main", tasks, notes, writing: writing(state) });

const saved = (over: Partial<Release> = {}): Release => ({
  id: "r1",
  milestoneId: "m1",
  repoId: "repo-a",
  repoName: "app",
  version: "v1.3.0",
  name: "Spring",
  state: "draft",
  prerelease: false,
  taskCount: 1,
  date: "2026-03-01T12:00:00Z",
  target: "main",
  targetCommit: "0123456789abcdef",
  tasks,
  leftOut: ["i4"],
  notes: "- Sort the inbox by age",
  notesEdited: false,
  writing: writing("none"),
  url: null,
  publishError: null,
  ...over,
});

function setup(releaseId: string | null = null) {
  const onClose = vi.fn();
  render(<ReleaseSheet milestoneId="m1" repos={repos} releaseId={releaseId} onClose={onClose} onPublished={vi.fn()} />);
  return { onClose };
}

const notes = () => screen.getByTestId("notes") as HTMLTextAreaElement;
const task = (key: string) => screen.getByRole("checkbox", { name: new RegExp(key) }) as HTMLInputElement;
const pause = (ms: number) => act(() => new Promise((done) => setTimeout(done, ms)));
const writeCalls = () => api.writeReleaseNotes.mock.calls as [string, string | null, string[], boolean][];

beforeEach(() => {
  for (const fn of Object.values(api)) fn.mockReset();
  api.previewRelease.mockResolvedValue(preview(PLAIN, "none"));
  api.writeReleaseNotes.mockResolvedValue(writing("writing"));
  api.release.mockResolvedValue(saved());
  api.releaseCi.mockResolvedValue({ state: "passing", failedCheck: null, problem: null });
  api.saveReleaseDraft.mockImplementation(async (input) => saved({ ...input, id: input.id ?? "r-new" }));
});

describe("ReleaseSheet and written notes", () => {
  it("asks for the notes once a new release opens, and stays usable while they are written", async () => {
    setup();
    await waitFor(() => expect(api.writeReleaseNotes).toHaveBeenCalledWith("repo-a", null, [], false));
    expect(await screen.findByText("Writing the notes…")).toBeTruthy();
    expect(notes().disabled).toBe(false);
    expect(task("EX-3").disabled).toBe(false);
    expect((screen.getByRole("button", { name: "Save draft" }) as HTMLButtonElement).disabled).toBe(false);
  });

  it("asks for a saved draft's notes with its own ticks", async () => {
    setup("r1");
    await waitFor(() => expect(api.writeReleaseNotes).toHaveBeenCalledTimes(1));
    const [repoId, , leftOut, again] = writeCalls()[0];
    expect([repoId, leftOut, again]).toEqual(["repo-a", ["i4"], false]);
  });

  it("asks once, two seconds after the last of a burst of ticks", async () => {
    setup();
    await waitFor(() => expect(api.writeReleaseNotes).toHaveBeenCalledTimes(1));
    await userEvent.click(task("EX-3"));
    await userEvent.click(task("EX-4"));
    await userEvent.click(task("EX-3"));
    await pause(1000);
    expect(api.writeReleaseNotes).toHaveBeenCalledTimes(1);
    await pause(1600);
    expect(api.writeReleaseNotes).toHaveBeenCalledTimes(2);
    expect(writeCalls()[1]).toEqual(["repo-a", null, ["i4"], false]);
  });

  it("never asks while the person has touched the notes", async () => {
    setup();
    await waitFor(() => expect(api.writeReleaseNotes).toHaveBeenCalledTimes(1));
    await userEvent.click(notes());
    await userEvent.type(notes(), " Mine.");
    await userEvent.click(task("EX-3"));
    await pause(2600);
    expect(api.writeReleaseNotes).toHaveBeenCalledTimes(1);
    expect(notes().value).toBe(`${PLAIN} Mine.`);
  });

  it("asks the preview again on a change to the writings while writing, and shows the written text", async () => {
    setup();
    await waitFor(() => expect(api.writeReleaseNotes).toHaveBeenCalledTimes(1));
    await screen.findByText("Writing the notes…");
    const previews = api.previewRelease.mock.calls.length;
    api.previewRelease.mockResolvedValue(preview(WRITTEN, "ready"));
    act(() => announce({ tables: ["release_writings"], issueIds: [], runIds: [], reloadAll: false }));
    await waitFor(() => expect(api.previewRelease.mock.calls.length).toBeGreaterThan(previews));
    await waitFor(() => expect(notes().value).toBe(WRITTEN));
    expect(screen.getByText("Written from 2 tasks.")).toBeTruthy();
  });

  it("replaces touched notes only when asked, then saves them as null", async () => {
    api.previewRelease.mockResolvedValue(preview(WRITTEN, "ready"));
    api.writeReleaseNotes.mockResolvedValue(writing("ready"));
    setup();
    await waitFor(() => expect(notes().value).toBe(WRITTEN));
    await userEvent.click(notes());
    await userEvent.type(notes(), " Mine.");
    await userEvent.click(screen.getByRole("button", { name: "Write the notes again" }));
    await userEvent.click(screen.getByRole("button", { name: "Replace" }));
    await waitFor(() => expect(api.writeReleaseNotes).toHaveBeenLastCalledWith("repo-a", null, [], true));
    await waitFor(() => expect(notes().value).toBe(WRITTEN));
    await userEvent.click(screen.getByRole("button", { name: "Save draft" }));
    await waitFor(() => expect(api.saveReleaseDraft).toHaveBeenCalledWith(expect.objectContaining({ notes: null })));
  });

  it("offers to replace a saved draft's edited notes, and its save clears them", async () => {
    const MINE = "My own words about this release.";
    api.release.mockResolvedValue(saved({ leftOut: [], notes: MINE, notesEdited: true, writing: writing("ready") }));
    api.previewRelease.mockResolvedValue(preview(WRITTEN, "ready"));
    api.writeReleaseNotes.mockResolvedValue(writing("ready"));
    setup("r1");
    await waitFor(() => expect(notes().value).toBe(MINE));
    expect(api.writeReleaseNotes).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Write the notes again" }));
    await userEvent.click(screen.getByRole("button", { name: "Replace" }));
    await waitFor(() => expect(api.writeReleaseNotes).toHaveBeenLastCalledWith("repo-a", "0123456789abcdef", [], true));
    await waitFor(() => expect(notes().value).toBe(WRITTEN));
    await userEvent.click(screen.getByRole("button", { name: "Save draft" }));
    await waitFor(() => expect(api.saveReleaseDraft).toHaveBeenCalledWith(expect.objectContaining({ id: "r1", notes: "" })));
  });
});

import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { Repo } from "../api";
import type { Release, ReleasePreview } from "../releaseApi";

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

// The notes editor stands in as a textarea: what matters here is when the sheet
// counts a change as the person's edit, not how TipTap draws the text.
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

const repo = (id: string, name: string, baseBookmark = "main") => ({ id, name, baseBookmark }) as unknown as Repo;
const repos = [repo("repo-a", "app"), repo("repo-b", "server", "trunk")];

const appTasks = [
  { issueId: "i3", key: "EX-3", title: "Sort the inbox by age", status: "done", prNumber: 41 },
  { issueId: "i4", key: "EX-4", title: "Keep the last filter", status: "done", prNumber: null },
];
const serverTasks = [{ issueId: "i9", key: "EX-9", title: "Faster start", status: "done", prNumber: 7 }];

const none = { state: "none", written: false, reason: null, taskCount: 0 } as const;

const previews: Record<string, ReleasePreview> = {
  "repo-a": { version: "v1.2.4", target: "main", tasks: appTasks, notes: "App notes.", writing: none },
  "repo-b": { version: "v0.4.1", target: "trunk", tasks: serverTasks, notes: "Server notes.", writing: none },
};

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
  tasks: appTasks,
  leftOut: ["i4"],
  notes: "Saved notes.",
  notesEdited: false,
  writing: none,
  url: null,
  publishError: null,
  ...over,
});

function setup(releaseId: string | null = null, offered: Repo[] = repos) {
  const onClose = vi.fn();
  render(<ReleaseSheet milestoneId="m1" repos={offered} releaseId={releaseId} onClose={onClose} onPublished={vi.fn()} />);
  return { onClose };
}

const notes = () => screen.getByTestId("notes") as HTMLTextAreaElement;
const version = () => screen.getByLabelText(/^Version/) as HTMLInputElement;
const target = () => screen.getByLabelText(/Target branch or commit/) as HTMLInputElement;
const prerelease = () => screen.getByRole("checkbox", { name: /Mark as a pre-release/ }) as HTMLInputElement;
const task = (key: string) => screen.getByRole("checkbox", { name: new RegExp(key) }) as HTMLInputElement;

async function chooseRepository(name: string) {
  await userEvent.click(screen.getByRole("button", { name: "Repository" }));
  await userEvent.click(screen.getByRole("option", { name }));
}

/** A preview answer that arrives only when the test says so. */
function later() {
  let resolve: (preview: ReleasePreview) => void = () => {};
  const promise = new Promise<ReleasePreview>((done) => (resolve = done));
  return { promise, resolve };
}

beforeEach(() => {
  for (const fn of Object.values(api)) fn.mockReset();
  api.previewRelease.mockImplementation(async (repoId: string, _target: string | null, leftOut: string[]) => ({
    ...previews[repoId],
    notes: leftOut.length ? `${previews[repoId].notes} Without ${leftOut.join(",")}.` : previews[repoId].notes,
  }));
  api.release.mockResolvedValue(saved());
  api.releaseCi.mockResolvedValue({ state: "passing", failedCheck: null, problem: null });
  api.saveReleaseDraft.mockImplementation(async (input) => saved({ ...input, id: input.id ?? "r-new" }));
  api.deleteReleaseDraft.mockResolvedValue(undefined);
  api.writeReleaseNotes.mockResolvedValue(none);
});

describe("ReleaseSheet, a new release", () => {
  it("prefills the version, target, tasks and notes from the first repository", async () => {
    setup();
    expect(screen.getByRole("dialog", { name: "New release" })).toBeTruthy();
    await waitFor(() => expect(version().value).toBe("v1.2.4"));
    expect(api.previewRelease).toHaveBeenCalledWith("repo-a", null, []);
    expect(target().value).toBe("main");
    expect((screen.getByLabelText(/^Name/) as HTMLInputElement).placeholder).toBe("v1.2.4");
    expect(task("EX-3").checked).toBe(true);
    expect(task("EX-4").checked).toBe(true);
    expect(notes().value).toBe("App notes.");
    expect(screen.queryByRole("button", { name: "Delete draft" })).toBeNull();
  });

  it("renders Version, Name and Target as text fields, so the theme's form rule reaches them", async () => {
    setup();
    await waitFor(() => expect(version().value).toBe("v1.2.4"));
    expect(version().getAttribute("type")).toBe("text");
    expect(screen.getByLabelText(/^Name/).getAttribute("type")).toBe("text");
    expect(target().getAttribute("type")).toBe("text");
  });

  it("puts Version and Name in one row, and the repository picker beside Target in another", async () => {
    setup();
    await waitFor(() => expect(version().value).toBe("v1.2.4"));
    const ident = version().closest(".rel-sheet-ident") as HTMLElement;
    expect(ident).not.toBeNull();
    expect(ident.contains(screen.getByLabelText(/^Name/))).toBe(true);
    const place = target().closest(".rel-sheet-place") as HTMLElement;
    expect(place).not.toBeNull();
    expect(place.contains(screen.getByRole("button", { name: "Repository" }))).toBe(true);
    expect(screen.getByRole("dialog", { name: "New release" }).querySelector(".new-milestone-pair")).toBeNull();
  });

  it("changes the version and tasks with the repository", async () => {
    setup();
    await waitFor(() => expect(version().value).toBe("v1.2.4"));
    await userEvent.click(task("EX-3"));
    await chooseRepository("server");
    await waitFor(() => expect(version().value).toBe("v0.4.1"));
    expect(api.previewRelease).toHaveBeenLastCalledWith("repo-b", null, []);
    expect(target().value).toBe("trunk");
    expect(task("EX-9").checked).toBe(true);
    expect(screen.queryByText(/EX-3/)).toBeNull();
    expect(notes().value).toBe("Server notes.");
  });

  it("keeps a typed version on a repository change", async () => {
    setup();
    await waitFor(() => expect(version().value).toBe("v1.2.4"));
    await userEvent.clear(version());
    await userEvent.type(version(), "v2.0.0");
    await chooseRepository("server");
    await waitFor(() => expect(task("EX-9")).toBeTruthy());
    expect(version().value).toBe("v2.0.0");
  });

  it("offers no repository choice with a single repository", async () => {
    setup(null, [repos[0]]);
    await waitFor(() => expect(version().value).toBe("v1.2.4"));
    expect(screen.queryByRole("button", { name: "Repository" })).toBeNull();
    const place = target().closest(".rel-sheet-place") as HTMLElement;
    expect(place).not.toBeNull();
    const repository = within(place).getByText("Repository");
    const field = repository.closest(".field") as HTMLElement;
    expect(field.contains(target())).toBe(false);
    expect(within(field).getByText("app")).toBeTruthy();
  });

  it("re-asks the prefill with an unticked task left out and shows the new notes", async () => {
    setup();
    await waitFor(() => expect(notes().value).toBe("App notes."));
    await userEvent.click(task("EX-3"));
    expect(api.previewRelease).toHaveBeenLastCalledWith("repo-a", null, ["i3"]);
    await waitFor(() => expect(notes().value).toBe("App notes. Without i3."));
    expect(task("EX-3").checked).toBe(false);
  });

  it("leaves edited notes alone on a tick and on a repository change", async () => {
    setup();
    await waitFor(() => expect(notes().value).toBe("App notes."));
    await userEvent.click(notes());
    await userEvent.type(notes(), " Mine.");
    await userEvent.click(task("EX-3"));
    await waitFor(() => expect(api.previewRelease).toHaveBeenLastCalledWith("repo-a", null, ["i3"]));
    expect(notes().value).toBe("App notes. Mine.");
    await chooseRepository("server");
    await waitFor(() => expect(version().value).toBe("v0.4.1"));
    expect(notes().value).toBe("App notes. Mine.");
  });

  it("does not count a change the editor makes without focus as an edit", async () => {
    setup();
    await waitFor(() => expect(notes().value).toBe("App notes."));
    // The editor normalising the server's text reports a change while nobody is in it.
    fireEvent.change(notes(), { target: { value: "App notes.\n" } });
    await userEvent.click(task("EX-3"));
    await waitFor(() => expect(notes().value).toBe("App notes. Without i3."));
  });

  it("asks the prefill again once the target stops changing", async () => {
    setup();
    await waitFor(() => expect(target().value).toBe("main"));
    await userEvent.clear(target());
    await userEvent.type(target(), "release/2");
    await waitFor(() => expect(api.previewRelease).toHaveBeenLastCalledWith("repo-a", "release/2", []), { timeout: 2000 });
    // Not once per keystroke.
    expect(api.previewRelease.mock.calls.filter(([, typed]) => typed !== null && typed !== "release/2")).toHaveLength(0);
  });

  it("drops a preview answer that is not for the latest request", async () => {
    setup();
    await waitFor(() => expect(notes().value).toBe("App notes."));
    const first = later();
    const second = later();
    api.previewRelease.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise);
    await userEvent.click(task("EX-3"));
    await userEvent.click(task("EX-4"));
    second.resolve({ ...previews["repo-a"], notes: "Latest." });
    await waitFor(() => expect(notes().value).toBe("Latest."));
    first.resolve({ ...previews["repo-a"], notes: "Stale." });
    await new Promise((done) => setTimeout(done, 20));
    expect(notes().value).toBe("Latest.");
  });

  it("ticks Pre-release for a version with a suffix, and a hand toggle holds", async () => {
    setup();
    await waitFor(() => expect(version().value).toBe("v1.2.4"));
    expect(prerelease().checked).toBe(false);
    await userEvent.type(version(), "-rc1");
    expect(prerelease().checked).toBe(true);
    await userEvent.click(prerelease());
    expect(prerelease().checked).toBe(false);
    await userEvent.type(version(), "x");
    expect(prerelease().checked).toBe(false);
  });

  it("will not save without a version", async () => {
    setup();
    await waitFor(() => expect(version().value).toBe("v1.2.4"));
    await userEvent.clear(version());
    expect((screen.getByRole("button", { name: "Save draft" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("saves the draft with notes null while unedited, and closes", async () => {
    const { onClose } = setup();
    await waitFor(() => expect(version().value).toBe("v1.2.4"));
    await userEvent.click(task("EX-4"));
    await userEvent.click(screen.getByRole("button", { name: "Save draft" }));
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(api.saveReleaseDraft).toHaveBeenCalledWith(
      expect.objectContaining({ milestoneId: "m1", repoId: "repo-a", version: "v1.2.4", target: "main", prerelease: false, leftOut: ["i4"], notes: null }),
    );
    expect(api.saveReleaseDraft.mock.calls[0][0].id).toBeUndefined();
  });

  it("sends edited notes as written", async () => {
    setup();
    await waitFor(() => expect(notes().value).toBe("App notes."));
    await userEvent.click(notes());
    await userEvent.type(notes(), " Mine.");
    await userEvent.click(screen.getByRole("button", { name: "Save draft" }));
    await waitFor(() => expect(api.saveReleaseDraft).toHaveBeenCalledWith(expect.objectContaining({ notes: "App notes. Mine." })));
  });

  it("shows a refusal in the sheet and keeps everything typed", async () => {
    api.saveReleaseDraft.mockRejectedValue(new Error("v1.2.4 is already a tag on app."));
    const { onClose } = setup();
    await waitFor(() => expect(version().value).toBe("v1.2.4"));
    await userEvent.type(screen.getByLabelText(/^Name/), "Spring");
    await userEvent.click(notes());
    await userEvent.type(notes(), " Mine.");
    await userEvent.click(screen.getByRole("button", { name: "Save draft" }));
    const dialog = screen.getByRole("dialog", { name: "New release" });
    await waitFor(() => expect(dialog.querySelector("p.error")?.textContent).toContain("v1.2.4 is already a tag on app."));
    expect(onClose).not.toHaveBeenCalled();
    expect(version().value).toBe("v1.2.4");
    expect((screen.getByLabelText(/^Name/) as HTMLInputElement).value).toBe("Spring");
    expect(notes().value).toBe("App notes. Mine.");
  });
});

describe("ReleaseSheet, a saved release", () => {
  it("reopens a draft as it was, without asking a new prefill", async () => {
    setup("r1");
    expect(await screen.findByRole("dialog", { name: "Edit draft release" })).toBeTruthy();
    expect(api.release).toHaveBeenCalledWith("r1");
    await waitFor(() => expect(version().value).toBe("v1.3.0"));
    expect((screen.getByLabelText(/^Name/) as HTMLInputElement).value).toBe("Spring");
    expect(target().value).toBe("main");
    expect(screen.getByText(/Fixed to/).textContent).toMatch(/0123456/);
    expect(task("EX-3").checked).toBe(true);
    expect(task("EX-4").checked).toBe(false);
    expect(notes().value).toBe("Saved notes.");
    expect(api.previewRelease).not.toHaveBeenCalled();
  });

  it("saves a reopened draft under its id", async () => {
    setup("r1");
    await waitFor(() => expect(version().value).toBe("v1.3.0"));
    await userEvent.click(screen.getByRole("button", { name: "Save draft" }));
    await waitFor(() =>
      expect(api.saveReleaseDraft).toHaveBeenCalledWith(expect.objectContaining({ id: "r1", version: "v1.3.0", name: "Spring", leftOut: ["i4"], notes: null })),
    );
  });

  it("deletes a draft after asking", async () => {
    const confirm = vi.spyOn(window, "confirm").mockReturnValue(true);
    const { onClose } = setup("r1");
    await waitFor(() => expect(version().value).toBe("v1.3.0"));
    await userEvent.click(screen.getByRole("button", { name: "Delete draft" }));
    expect(confirm).toHaveBeenCalled();
    await waitFor(() => expect(api.deleteReleaseDraft).toHaveBeenCalledWith("r1"));
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    confirm.mockRestore();
  });

  it("keeps the draft when the deletion is not confirmed", async () => {
    const confirm = vi.spyOn(window, "confirm").mockReturnValue(false);
    setup("r1");
    await waitFor(() => expect(version().value).toBe("v1.3.0"));
    await userEvent.click(screen.getByRole("button", { name: "Delete draft" }));
    expect(api.deleteReleaseDraft).not.toHaveBeenCalled();
    confirm.mockRestore();
  });

  it("opens a published release read-only", async () => {
    api.release.mockResolvedValue(
      saved({ version: "v1.0.0", name: "Spring", state: "published", url: "https://github.com/example/app/releases/tag/v1.0.0" }),
    );
    setup("r1");
    const dialog = await screen.findByRole("dialog", { name: "v1.0.0 · Spring · published" });
    await waitFor(() => expect(version().value).toBe("v1.0.0"));
    for (const field of within(dialog).getAllByRole("textbox")) expect((field as HTMLInputElement).disabled).toBe(true);
    for (const box of within(dialog).getAllByRole("checkbox")) expect((box as HTMLInputElement).disabled).toBe(true);
    expect(within(dialog).queryByRole("button", { name: "Save draft" })).toBeNull();
    expect(within(dialog).queryByRole("button", { name: "Delete draft" })).toBeNull();
    expect(within(dialog).getByRole("button", { name: "Close" })).toBeTruthy();
    const github = within(dialog).getByRole("link", { name: "View on GitHub" });
    expect(github.getAttribute("href")).toBe("https://github.com/example/app/releases/tag/v1.0.0");
  });
});

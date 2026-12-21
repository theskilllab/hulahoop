import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { Repo } from "../api";
import type { CiLine, Release, ReleasePreview } from "../releaseApi";

// The CI line and publishing in the sheet: CI shows for a saved draft whose
// target is as saved; "Publish to GitHub" saves, reads CI, then asks once;
// confirming only publishes, and a refusal shows in the sheet with the draft kept.

const api = vi.hoisted(() => ({
  previewRelease: vi.fn(),
  release: vi.fn(),
  saveReleaseDraft: vi.fn(),
  deleteReleaseDraft: vi.fn(),
  milestoneReleases: vi.fn(),
  issueRelease: vi.fn(),
  writeReleaseNotes: vi.fn(),
  releaseCi: vi.fn(),
  publishRelease: vi.fn(),
  contentsWriteMissing: vi.fn(),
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
const tasks = [{ issueId: "i3", key: "EX-3", title: "Sort the inbox by age", status: "done", prNumber: null }];
const none = { state: "none", written: false, reason: null, taskCount: 0 } as const;
const preview: ReleasePreview = { version: "v1.3.0", target: "main", tasks, notes: "App notes.", writing: none };

const saved = (over: Partial<Release> = {}): Release => ({
  id: "r1",
  milestoneId: "m1",
  repoId: "repo-a",
  repoName: "app",
  version: "v1.3.0",
  name: null,
  state: "draft",
  prerelease: false,
  taskCount: 1,
  date: "2026-03-01T12:00:00Z",
  target: "main",
  targetCommit: "0123456789abcdef",
  tasks,
  leftOut: [],
  notes: "Saved notes.",
  notesEdited: false,
  writing: none,
  url: null,
  publishError: null,
  ...over,
});

const ci = (over: Partial<CiLine> = {}): CiLine => ({ state: "passing", failedCheck: null, problem: null, ...over });

function setup(releaseId: string | null = "r1") {
  const onClose = vi.fn();
  const onPublished = vi.fn();
  render(<ReleaseSheet milestoneId="m1" repos={repos} releaseId={releaseId} onClose={onClose} onPublished={onPublished} />);
  return { onClose, onPublished };
}

const version = () => screen.getByLabelText(/^Version/) as HTMLInputElement;
const target = () => screen.getByLabelText(/Target branch or commit/) as HTMLInputElement;
const button = (name: string) => screen.getByRole("button", { name }) as HTMLButtonElement;
const question = () => document.querySelector(".review-bar[role='alert']");

async function askPublish() {
  await waitFor(() => expect(version().value).toBe("v1.3.0"));
  await userEvent.click(button("Publish to GitHub"));
  await waitFor(() => expect(question()).not.toBeNull());
}

beforeEach(() => {
  for (const fn of Object.values(api)) fn.mockReset();
  api.previewRelease.mockResolvedValue(preview);
  api.release.mockResolvedValue(saved());
  api.saveReleaseDraft.mockImplementation(async (input) => saved({ ...input, id: input.id ?? "r-new" }));
  api.writeReleaseNotes.mockResolvedValue(none);
  api.releaseCi.mockResolvedValue(ci());
  api.publishRelease.mockResolvedValue(saved({ state: "published", url: "https://github.com/o/app/releases/tag/v1.3.0" }));
});

describe("ReleaseSheet, the CI line", () => {
  it("shows a saved draft's CI on open, and asks again from its button", async () => {
    api.releaseCi.mockResolvedValue(ci({ state: "failing", failedCheck: "build-docs" }));
    setup();
    expect(await screen.findByText("CI failing")).toBeTruthy();
    expect(api.releaseCi).toHaveBeenCalledWith("r1");
    expect(screen.getByText(/build-docs failed/)).toBeTruthy();
    await userEvent.click(button("Check CI again"));
    await waitFor(() => expect(api.releaseCi).toHaveBeenCalledTimes(2));
  });

  it("asks a new draft to be saved first", async () => {
    setup(null);
    await waitFor(() => expect(version().value).toBe("v1.3.0"));
    expect(screen.getByText("Save the draft to check CI.")).toBeTruthy();
    expect(api.releaseCi).not.toHaveBeenCalled();
  });

  it("asks for a save once a saved draft's target is changed, without asking CI for the typed target", async () => {
    setup();
    await screen.findByText("CI passing");
    await userEvent.type(target(), "-next");
    expect(screen.getByText("Save the draft to check CI.")).toBeTruthy();
    expect(screen.queryByText("CI passing")).toBeNull();
    await new Promise((done) => setTimeout(done, 500));
    expect(api.releaseCi).toHaveBeenCalledTimes(1);
  });

  it("never disables anything while CI fails", async () => {
    api.releaseCi.mockResolvedValue(ci({ state: "failing", failedCheck: "build-docs" }));
    setup();
    await screen.findByText("CI failing");
    expect(button("Publish to GitHub").disabled).toBe(false);
    expect(button("Save draft").disabled).toBe(false);
    expect(version().disabled).toBe(false);
  });

  it("shows no CI line and no Publish to GitHub on a published release", async () => {
    api.release.mockResolvedValue(saved({ state: "published", url: "https://github.com/o/app/releases/tag/v1.3.0" }));
    setup();
    await waitFor(() => expect(version().value).toBe("v1.3.0"));
    expect(document.querySelector(".rel-ci")).toBeNull();
    expect(screen.queryByRole("button", { name: "Publish to GitHub" })).toBeNull();
    expect(api.releaseCi).not.toHaveBeenCalled();
  });
});

describe("ReleaseSheet, publishing", () => {
  it("offers Publish to GitHub beside a secondary Save draft", async () => {
    setup(null);
    await waitFor(() => expect(version().value).toBe("v1.3.0"));
    expect(button("Publish to GitHub").className).toMatch(/\bprimary\b/);
    expect(button("Save draft").className).toMatch(/\bsecondary\b/);
    await userEvent.clear(version());
    expect(button("Publish to GitHub").disabled).toBe(true);
  });

  it("saves, reads the saved draft's CI, then asks once, with the fields locked", async () => {
    setup(null);
    await askPublish();
    expect(api.saveReleaseDraft).toHaveBeenCalledTimes(1);
    expect(api.saveReleaseDraft.mock.calls[0][0].id).toBeUndefined();
    expect(api.releaseCi).toHaveBeenCalledWith("r-new");
    expect(api.publishRelease).not.toHaveBeenCalled();
    expect(question()?.textContent).toContain("Create tag v1.3.0 on app and publish?");
    expect(button("Publish").className).toMatch(/\bprimary\b/);
    expect(version().disabled).toBe(true);
    expect(target().disabled).toBe(true);
    expect(button("Publish to GitHub").disabled).toBe(true);
    expect(button("Save draft").disabled).toBe(true);
  });

  it("repeats CI that is not passing and offers Publish anyway", async () => {
    api.releaseCi.mockResolvedValue(ci({ state: "failing", failedCheck: "build-docs" }));
    setup();
    await askPublish();
    expect(question()?.textContent).toContain("CI is failing: build-docs.");
    expect(button("Publish anyway").className).toMatch(/\bdanger\b/);
  });

  it("closes the question on Not yet, unlocks the fields and keeps the saved draft", async () => {
    const { onClose } = setup(null);
    await askPublish();
    await userEvent.click(button("Not yet"));
    expect(question()).toBeNull();
    expect(version().disabled).toBe(false);
    expect(onClose).not.toHaveBeenCalled();
    expect(api.publishRelease).not.toHaveBeenCalled();
    expect(screen.getByRole("dialog", { name: "Edit draft release" })).toBeTruthy();
  });

  it("shows a refused save in the sheet and asks nothing", async () => {
    api.saveReleaseDraft.mockRejectedValue(new Error("v1.3.0 is already a tag on app."));
    const { onClose } = setup(null);
    await waitFor(() => expect(version().value).toBe("v1.3.0"));
    await userEvent.click(button("Publish to GitHub"));
    await waitFor(() => expect(document.querySelector("p.error")?.textContent).toContain("v1.3.0 is already a tag on app."));
    expect(question()).toBeNull();
    expect(api.releaseCi).not.toHaveBeenCalled();
    expect(api.publishRelease).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
  });

  it("publishes on confirm without saving again, and hands the published release on", async () => {
    const { onPublished, onClose } = setup();
    await askPublish();
    await userEvent.click(button("Publish"));
    await waitFor(() => expect(onPublished).toHaveBeenCalledTimes(1));
    expect(api.publishRelease).toHaveBeenCalledTimes(1);
    expect(api.publishRelease).toHaveBeenCalledWith("r1");
    expect(api.saveReleaseDraft).toHaveBeenCalledTimes(1);
    expect(onPublished.mock.calls[0][0]).toMatchObject({ state: "published", version: "v1.3.0" });
    expect(onClose).not.toHaveBeenCalled();
  });

  it("shows a publish refused as a draft's publishError, closes the question and keeps the sheet", async () => {
    api.publishRelease.mockResolvedValue(saved({ publishError: "`v1.3.0` is already a tag on o/app." }));
    const { onPublished, onClose } = setup();
    await askPublish();
    await userEvent.click(button("Publish"));
    const dialog = screen.getByRole("dialog", { name: "Edit draft release" });
    await waitFor(() => expect(dialog.querySelector("p.error[role='alert']")?.textContent).toContain("`v1.3.0` is already a tag on o/app."));
    expect(question()).toBeNull();
    expect(onPublished).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
    expect(within(dialog).getByRole("button", { name: "Publish to GitHub" })).toBeTruthy();
  });

  it("shows a publish that throws in the sheet", async () => {
    api.publishRelease.mockRejectedValue(new Error("GitHub did not answer."));
    const { onPublished } = setup();
    await askPublish();
    await userEvent.click(button("Publish"));
    await waitFor(() => expect(document.querySelector("p.error")?.textContent).toContain("GitHub did not answer."));
    expect(question()).toBeNull();
    expect(onPublished).not.toHaveBeenCalled();
  });
});

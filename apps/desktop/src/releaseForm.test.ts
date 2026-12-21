import { describe, expect, it } from "vitest";
import type { Release, ReleasePreview } from "./releaseApi";
import { initialForm, releaseForm, type FormAction, type FormState } from "./releaseForm";

// The sheet's state as a pure reducer: the server writes the notes (D2), only a
// change made in the notes box counts as an edit (D3), the app does not judge a
// version (D4) and version/target follow the repository until typed in (D5).

const tasks = [
  { issueId: "i3", key: "EX-3", title: "Sort the inbox by age", status: "done", prNumber: null },
  { issueId: "i4", key: "EX-4", title: "Keep the last filter", status: "done", prNumber: null },
];

const preview = (over: Partial<ReleasePreview> = {}): ReleasePreview => ({
  version: "v1.2.4",
  target: "main",
  tasks,
  notes: "Two things changed.",
  writing: initialForm.writing,
  ...over,
});

const saved = (over: Partial<Release> = {}): Release => ({
  id: "r1",
  milestoneId: "m1",
  repoId: "repo-a",
  repoName: "app",
  version: "v1.3.0",
  name: "Spring",
  state: "draft",
  prerelease: false,
  taskCount: 2,
  date: "2026-03-01T00:00:00Z",
  target: "main",
  targetCommit: "0123456789abcdef",
  tasks,
  leftOut: ["i4"],
  notes: "Saved text.",
  notesEdited: false,
  writing: initialForm.writing,
  url: null,
  publishError: null,
  ...over,
});

const run = (...actions: FormAction[]): FormState => actions.reduce(releaseForm, initialForm);
const opened = (over: Partial<ReleasePreview> = {}): FormAction => ({ type: "opened", repoId: "repo-a", preview: preview(over) });

describe("releaseForm", () => {
  it("opens a new release from the repository's preview, all tasks ticked, notes left to the server", () => {
    const state = run(opened());
    expect(state).toMatchObject({ repoId: "repo-a", version: "v1.2.4", target: "main", tasks, leftOut: [] });
    expect(state.notes).toBeNull();
    expect(state.prefill).toBe("Two things changed.");
    expect(state.prerelease).toBe(false);
  });

  it("follows the repository with the version and target until they are typed in, and resets the ticks", () => {
    const followed = run(
      opened(),
      { type: "tick", issueId: "i3" },
      { type: "repository", repoId: "repo-b" },
      { type: "preview", preview: preview({ version: "v0.4.1", target: "trunk", tasks: [tasks[1]] }) },
    );
    expect(followed).toMatchObject({ repoId: "repo-b", version: "v0.4.1", target: "trunk", tasks: [tasks[1]], leftOut: [] });

    const typed = run(
      opened(),
      { type: "version", text: "v2.0.0" },
      { type: "target", text: "release/2" },
      { type: "repository", repoId: "repo-b" },
      { type: "preview", preview: preview({ version: "v0.4.1", target: "trunk" }) },
    );
    expect(typed).toMatchObject({ repoId: "repo-b", version: "v2.0.0", target: "release/2", versionTyped: true, targetTyped: true });
  });

  it("leaves a task out on a tick and in again on a second tick", () => {
    expect(run(opened(), { type: "tick", issueId: "i3" }).leftOut).toEqual(["i3"]);
    expect(run(opened(), { type: "tick", issueId: "i3" }, { type: "tick", issueId: "i3" }).leftOut).toEqual([]);
  });

  it("shows the server's new prefill while the notes are unedited", () => {
    const state = run(opened(), { type: "tick", issueId: "i3" }, { type: "preview", preview: preview({ notes: "One thing changed." }) });
    expect(state.notes).toBeNull();
    expect(state.prefill).toBe("One thing changed.");
    expect(state.leftOut).toEqual(["i3"]);
  });

  it("keeps edited notes on a tick and on a repository change", () => {
    const state = run(
      opened(),
      { type: "notes", markdown: "My own words." },
      { type: "tick", issueId: "i3" },
      { type: "preview", preview: preview({ notes: "One thing changed." }) },
      { type: "repository", repoId: "repo-b" },
      { type: "preview", preview: preview({ notes: "Other repository." }) },
    );
    expect(state.notes).toBe("My own words.");
  });

  it("ticks Pre-release for a version with a suffix, until it is toggled by hand", () => {
    expect(run(opened(), { type: "version", text: "v2.0.0-rc1" }).prerelease).toBe(true);
    expect(run(opened(), { type: "version", text: "v2.0.0-rc1" }, { type: "version", text: "v2.0.0" }).prerelease).toBe(false);
    expect(run(opened({ version: "v1.2.4-beta.2" })).prerelease).toBe(true);

    const held = run(opened(), { type: "prerelease", value: true }, { type: "version", text: "v2.0.0" });
    expect(held).toMatchObject({ prerelease: true, prereleaseSet: true });
    const off = run(opened(), { type: "prerelease", value: false }, { type: "version", text: "v2.0.0-rc1" });
    expect(off.prerelease).toBe(false);
  });

  it("does not judge a version", () => {
    expect(run(opened(), { type: "version", text: "not a version" }).error).toBeNull();
  });

  it("reopens a saved draft as it was, its notes the prefill unless they were edited", () => {
    const state = run({ type: "opened", release: saved() });
    expect(state).toMatchObject({ repoId: "repo-a", version: "v1.3.0", name: "Spring", target: "main", leftOut: ["i4"], tasks });
    expect(state.notes).toBeNull();
    expect(state.prefill).toBe("Saved text.");

    const edited = run({ type: "opened", release: saved({ notesEdited: true, notes: "Hand written." }) });
    expect(edited.notes).toBe("Hand written.");
  });

  it("keeps what was typed when the server refuses", () => {
    const state = run(
      opened(),
      { type: "version", text: "v9" },
      { type: "name", text: "Nine" },
      { type: "notes", markdown: "Kept." },
      { type: "refused", message: "That version is already a tag." },
    );
    expect(state).toMatchObject({ version: "v9", name: "Nine", notes: "Kept.", error: "That version is already a tag.", busy: false });
  });
});

import { describe, expect, it } from "vitest";
import type { Release } from "./releaseApi";
import { initialForm, releaseForm, type FormAction, type FormState } from "./releaseForm";

// The publish question in the sheet's state: the save before it ("kept") must
// not touch tasks, ticks or notes; "asking" puts the question up, "notYet" and
// a refusal take it down.

const tasks = [
  { issueId: "i3", key: "EX-3", title: "Sort the inbox by age", status: "done", prNumber: null },
  { issueId: "i4", key: "EX-4", title: "Keep the last filter", status: "done", prNumber: null },
];

const saved = (over: Partial<Release> = {}): Release => ({
  id: "r1",
  milestoneId: "m1",
  repoId: "repo-a",
  repoName: "app",
  version: "v1.3.0",
  name: null,
  state: "draft",
  prerelease: false,
  taskCount: 2,
  date: "2026-03-01T00:00:00Z",
  target: "main",
  targetCommit: "0123456789abcdef",
  tasks,
  leftOut: [],
  notes: "Saved text.",
  notesEdited: false,
  writing: initialForm.writing,
  url: null,
  publishError: null,
  ...over,
});

const run = (...actions: FormAction[]): FormState => actions.reduce(releaseForm, initialForm);

describe("releaseForm, the publish question", () => {
  it("starts with no question up", () => {
    expect(initialForm.confirming).toBe(false);
  });

  it("takes the kept release's version, target and stored notes, and keeps tasks, ticks and notes", () => {
    const before = run(
      { type: "opened", release: saved() },
      { type: "tick", issueId: "i4" },
      { type: "notes", markdown: "My words." },
      { type: "version", text: " v1.3.1 " },
      { type: "saving" },
    );
    const after = releaseForm(before, { type: "kept", release: saved({ version: "v1.3.1", target: "main", tasks: [], notesEdited: true }) });
    expect(after).toMatchObject({ version: "v1.3.1", target: "main", notesStored: true, busy: true });
    expect(after.tasks).toEqual(tasks);
    expect(after.leftOut).toEqual(["i4"]);
    expect(after.notes).toBe("My words.");
  });

  it("puts the question up when asking, and takes it down on Not yet", () => {
    const asking = run({ type: "opened", release: saved() }, { type: "saving" }, { type: "asking" });
    expect(asking).toMatchObject({ confirming: true, busy: false });
    expect(releaseForm(asking, { type: "notYet" }).confirming).toBe(false);
  });

  it("takes the question down on a refusal", () => {
    const refused = run({ type: "opened", release: saved() }, { type: "asking" }, { type: "saving" }, { type: "refused", message: "No." });
    expect(refused).toMatchObject({ confirming: false, busy: false, error: "No." });
  });
});

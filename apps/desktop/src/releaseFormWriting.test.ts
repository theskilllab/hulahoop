import { describe, expect, it } from "vitest";
import type { NotesWriting, ReleasePreview } from "./releaseApi";
import { initialForm, notesToSave, releaseForm, type FormAction, type FormState } from "./releaseForm";

// Written notes reach the sheet through the reducer: untouched notes follow the
// server's text as it is written; notes the person touched never change by
// themselves; Replace (notesReset) gives the notes back to the server.

const tasks = [
  { issueId: "i3", key: "EX-3", title: "Sort the inbox by age", status: "done", prNumber: null },
  { issueId: "i4", key: "EX-4", title: "Keep the last filter", status: "done", prNumber: null },
];

const writing = (over: Partial<NotesWriting> = {}): NotesWriting => ({ state: "writing", written: false, reason: null, taskCount: 2, ...over });
const ready = writing({ state: "ready", written: true });

const preview = (over: Partial<ReleasePreview> = {}): ReleasePreview => ({
  version: "v1.2.4",
  target: "main",
  tasks,
  notes: "- Sort the inbox by age\n- Keep the last filter",
  writing: writing({ state: "none" }),
  ...over,
});

const run = (...actions: FormAction[]): FormState => actions.reduce(releaseForm, initialForm);
const opened: FormAction = { type: "opened", repoId: "repo-a", preview: preview() };

describe("releaseForm and written notes", () => {
  it("keeps the writing state a preview brings, from the first one on", () => {
    expect(run(opened).writing).toEqual(writing({ state: "none" }));
    const asked = run(opened, { type: "writing", writing: writing() });
    expect(asked.writing.state).toBe("writing");
    expect(asked.notes).toBeNull();
  });

  it("shows the written text in untouched notes once a preview brings it", () => {
    const state = run(opened, { type: "writing", writing: writing() }, { type: "preview", preview: preview({ notes: "Search is here.", writing: ready }) });
    expect(state.notes).toBeNull();
    expect(state.prefill).toBe("Search is here.");
    expect(state.writing).toEqual(ready);
  });

  it("never changes notes the person touched, on a preview, a writing or a reload", () => {
    const state = run(
      opened,
      { type: "notes", markdown: "My own words." },
      { type: "writing", writing: writing() },
      { type: "preview", preview: preview({ notes: "Search is here.", writing: ready }) },
    );
    expect(state.notes).toBe("My own words.");
    expect(state.writing.state).toBe("ready");
  });

  it("gives the notes back to the server on notesReset", () => {
    const state = run(
      opened,
      { type: "preview", preview: preview({ notes: "Search is here.", writing: ready }) },
      { type: "notes", markdown: "My own words." },
      { type: "notesReset" },
    );
    expect(state.notes).toBeNull();
    expect(state.prefill).toBe("Search is here.");
  });

  it("takes a saved draft's writing state when it opens", () => {
    const state = run(openedDraft(false));
    expect(state.notes).toBeNull();
    expect(state.prefill).toBe("Search is here.");
    expect(state.writing).toEqual(ready);
    expect(notesToSave(state)).toBeNull();
  });

  it("clears a saved draft's edited notes on save once they are given back, and keeps them otherwise", () => {
    const edited = run(openedDraft(true));
    expect(edited.notes).toBe("Search is here.");
    expect(notesToSave(edited)).toBe("Search is here.");
    const reset = run(openedDraft(true), { type: "notesReset" });
    expect(reset.notes).toBeNull();
    expect(notesToSave(reset)).toBe("");
  });

  it("sends null for a new release whose notes were given back", () => {
    expect(notesToSave(run(opened, { type: "notes", markdown: "Mine." }, { type: "notesReset" }))).toBeNull();
  });
});

function openedDraft(notesEdited: boolean): FormAction {
  return {
    type: "opened",
    release: {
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
      notes: "Search is here.",
      notesEdited,
      writing: ready,
      url: null,
      publishError: null,
    },
  };
}

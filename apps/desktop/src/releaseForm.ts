import type { NotesWriting, Release, ReleasePreview, ReleaseTask } from "./releaseApi";

/**
 * The New release sheet's state. The server writes the notes: while `notes` is
 * null the sheet shows `prefill`, the server's text for the current choices.
 */
export interface FormState {
  repoId: string;
  version: string;
  /** The person typed the version, so a repository change leaves it alone. */
  versionTyped: boolean;
  name: string;
  target: string;
  /** The person typed the target, so a repository change leaves it alone. */
  targetTyped: boolean;
  tasks: ReleaseTask[];
  leftOut: string[];
  /** The person's own notes; null keeps the server's prefill. */
  notes: string | null;
  prefill: string;
  /** The saved draft holds the person's notes: a save that drops them must clear them. */
  notesStored: boolean;
  /** Where the written notes stand; untouched notes show them through `prefill`. */
  writing: NotesWriting;
  prerelease: boolean;
  /** The person toggled Pre-release, so the version no longer decides it. */
  prereleaseSet: boolean;
  error: string | null;
  busy: boolean;
  /** The publish question is up; the fields stay as saved until it is answered. */
  confirming: boolean;
}

/**
 * What can happen to the sheet. `notes` is only a change made in the notes box;
 * `notesReset` gives the notes back to the server.
 */
export type FormAction =
  | { type: "opened"; repoId: string; preview: ReleasePreview }
  | { type: "opened"; release: Release }
  | { type: "repository"; repoId: string }
  | { type: "preview"; preview: ReleasePreview }
  | { type: "version"; text: string }
  | { type: "name"; text: string }
  | { type: "target"; text: string }
  | { type: "tick"; issueId: string }
  | { type: "notes"; markdown: string }
  | { type: "notesReset" }
  | { type: "writing"; writing: NotesWriting }
  | { type: "prerelease"; value: boolean }
  | { type: "saving" }
  | { type: "kept"; release: Release }
  | { type: "asking" }
  | { type: "notYet" }
  | { type: "refused"; message: string };

export const initialForm: FormState = {
  repoId: "",
  version: "",
  versionTyped: false,
  name: "",
  target: "",
  targetTyped: false,
  tasks: [],
  leftOut: [],
  notes: null,
  prefill: "",
  notesStored: false,
  writing: { state: "none", written: false, reason: null, taskCount: 0 },
  prerelease: false,
  prereleaseSet: false,
  error: null,
  busy: false,
  confirming: false,
};

/** A version with a suffix after its numbers, such as `v2.0.0-rc1`. */
const hasSuffix = (version: string) => /\d-.+$/.test(version);

function withVersion(state: FormState, version: string): FormState {
  return { ...state, version, prerelease: state.prereleaseSet ? state.prerelease : hasSuffix(version) };
}

function opened(action: Extract<FormAction, { type: "opened" }>): FormState {
  if ("preview" in action) {
    return arrived({ ...initialForm, repoId: action.repoId }, action.preview);
  }
  const release = action.release;
  return {
    ...initialForm,
    repoId: release.repoId,
    version: release.version,
    versionTyped: true,
    name: release.name ?? "",
    target: release.target,
    targetTyped: true,
    tasks: release.tasks,
    leftOut: release.leftOut,
    notes: release.notesEdited ? release.notes : null,
    prefill: release.notes,
    notesStored: release.notesEdited,
    writing: release.writing,
    prerelease: release.prerelease,
    prereleaseSet: true,
  };
}

/** A preview answer: the tasks and prefill always, version and target while untyped. */
function arrived(state: FormState, preview: ReleasePreview): FormState {
  const ids = new Set(preview.tasks.map((task) => task.issueId));
  const next = {
    ...state,
    tasks: preview.tasks,
    leftOut: state.leftOut.filter((id) => ids.has(id)),
    prefill: preview.notes,
    writing: preview.writing,
    target: state.targetTyped ? state.target : preview.target,
  };
  return state.versionTyped ? next : withVersion(next, preview.version);
}

/**
 * The notes a save sends: the person's own, or null to keep the server's. When
 * the person gave back notes the draft stores, blank text clears them, since
 * null would keep them.
 */
export function notesToSave(state: FormState): string | null {
  return state.notes ?? (state.notesStored ? "" : null);
}

/** The sheet's reducer; it never judges a version, the server does on save. */
export function releaseForm(state: FormState, action: FormAction): FormState {
  switch (action.type) {
    case "opened":
      return opened(action);
    case "repository":
      return { ...state, repoId: action.repoId, leftOut: [], error: null };
    case "preview":
      return arrived(state, action.preview);
    case "version":
      return { ...withVersion(state, action.text), versionTyped: true, error: null };
    case "name":
      return { ...state, name: action.text };
    case "target":
      return { ...state, target: action.text, targetTyped: true, error: null };
    case "tick": {
      const out = state.leftOut.includes(action.issueId);
      return { ...state, leftOut: out ? state.leftOut.filter((id) => id !== action.issueId) : [...state.leftOut, action.issueId] };
    }
    case "notes":
      return { ...state, notes: action.markdown };
    case "notesReset":
      return { ...state, notes: null };
    case "writing":
      return { ...state, writing: action.writing };
    case "prerelease":
      return { ...state, prerelease: action.value, prereleaseSet: true };
    case "saving":
      return { ...state, busy: true, error: null };
    case "kept":
      // Tasks, ticks and notes stay: a just-saved draft can come back without
      // tasks until a fetch records its commit.
      return { ...state, version: action.release.version, target: action.release.target, notesStored: action.release.notesEdited };
    case "asking":
      return { ...state, busy: false, confirming: true };
    case "notYet":
      return { ...state, confirming: false };
    case "refused":
      return { ...state, busy: false, confirming: false, error: action.message };
  }
}

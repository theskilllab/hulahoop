import type { Release, ReleasePreview, ReleaseTask } from "./releaseApi";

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
  prerelease: boolean;
  /** The person toggled Pre-release, so the version no longer decides it. */
  prereleaseSet: boolean;
  error: string | null;
  busy: boolean;
}

/** What can happen to the sheet. `notes` is only a change made in the notes box. */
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
  | { type: "prerelease"; value: boolean }
  | { type: "saving" }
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
  prerelease: false,
  prereleaseSet: false,
  error: null,
  busy: false,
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
    target: state.targetTyped ? state.target : preview.target,
  };
  return state.versionTyped ? next : withVersion(next, preview.version);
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
    case "prerelease":
      return { ...state, prerelease: action.value, prereleaseSet: true };
    case "saving":
      return { ...state, busy: true, error: null };
    case "refused":
      return { ...state, busy: false, error: action.message };
  }
}

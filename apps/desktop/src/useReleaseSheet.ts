import { useCallback, useEffect, useReducer, useRef, useState } from "react";
import { initialForm, notesToSave, releaseForm, type FormAction, type FormState } from "./releaseForm";
import { useReleaseCi } from "./useReleaseCi";
import { useReleaseNotes } from "./useReleaseNotes";
// Imported through the module so a test that stands in for the requests reaches the hook too.
import {
  deleteReleaseDraft,
  previewRelease,
  publishRelease,
  release as readRelease,
  saveReleaseDraft,
  type DraftInput,
  type Release,
} from "./releaseApi";

/** How long the target must stay unchanged before the prefill is asked again. */
const TARGET_PAUSE_MS = 400;

const message = (cause: unknown) => (cause instanceof Error ? cause.message : String(cause));

/**
 * What to preview at: a saved draft's fixed commit while its target is as
 * saved, the typed target, or the repository's base when nothing was typed.
 */
function previewTarget(state: FormState, saved: Release | null): string | null {
  if (saved?.targetCommit && state.target === saved.target) return saved.targetCommit;
  return state.targetTyped ? state.target : null;
}

/**
 * Runs the New release sheet: opens it from a saved release or from the first
 * repository's preview, asks the prefill again when a choice changes, and
 * keeps only the answer to the latest question.
 */
export function useReleaseSheet({
  milestoneId,
  firstRepoId,
  releaseId,
  onClose,
  onPublished,
}: {
  milestoneId: string;
  firstRepoId: string;
  releaseId: string | null;
  onClose: () => void;
  onPublished: (release: Release) => void;
}) {
  const [state, dispatch] = useReducer(releaseForm, initialForm);
  const [saved, setSaved] = useState<Release | null>(null);
  const [changed, setChanged] = useState(false);
  const [targetEdits, setTargetEdits] = useState(0);
  const ticket = useRef(0);

  const ask = useCallback(async (repoId: string, target: string | null, leftOut: string[], open = false) => {
    const mine = ++ticket.current;
    try {
      const preview = await previewRelease(repoId, target, leftOut);
      if (mine !== ticket.current) return;
      dispatch(open ? { type: "opened", repoId, preview } : { type: "preview", preview });
    } catch (cause) {
      if (mine === ticket.current) dispatch({ type: "refused", message: message(cause) });
    }
  }, []);

  useEffect(() => {
    if (!releaseId) {
      void ask(firstRepoId, null, [], true);
      return;
    }
    const mine = ++ticket.current;
    readRelease(releaseId).then(
      (found) => {
        if (mine !== ticket.current) return;
        setSaved(found);
        dispatch({ type: "opened", release: found });
      },
      (cause) => dispatch({ type: "refused", message: message(cause) }),
    );
    // eslint-disable-next-line react-hooks/exhaustive-deps -- opened once; another release remounts the sheet
  }, []);

  const ci = useReleaseCi(saved, state.target);
  const target = previewTarget(state, saved);
  const written = useReleaseNotes({
    state,
    dispatch,
    target,
    published: saved?.state === "published",
    reload: () => ask(state.repoId, target, state.leftOut),
  });
  useEffect(() => {
    if (targetEdits === 0) return;
    const timer = setTimeout(() => void ask(state.repoId, target, state.leftOut), TARGET_PAUSE_MS);
    return () => clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- only a typed target waits for a pause
  }, [targetEdits]);

  /** A change the person made in a field; only these make a close ask first. */
  function edit(action: FormAction) {
    setChanged(true);
    dispatch(action);
  }

  function draft(): DraftInput {
    return {
      id: saved?.id,
      milestoneId: saved?.milestoneId ?? milestoneId,
      repoId: state.repoId,
      version: state.version.trim(),
      name: state.name.trim() || null,
      target: state.target,
      prerelease: state.prerelease,
      leftOut: state.leftOut,
      notes: notesToSave(state),
    };
  }

  const actions = {
    edit,
    repository(repoId: string) {
      edit({ type: "repository", repoId });
      void ask(repoId, state.targetTyped ? state.target : null, []);
    },
    tick(issueId: string) {
      edit({ type: "tick", issueId });
      const leftOut = state.leftOut.includes(issueId) ? state.leftOut.filter((id) => id !== issueId) : [...state.leftOut, issueId];
      void ask(state.repoId, target, leftOut);
      written.ticked();
    },
    writeAgain: written.again,
    replaceNotes() {
      setChanged(true);
      written.replace();
    },
    target(text: string) {
      edit({ type: "target", text });
      setTargetEdits((count) => count + 1);
    },
    async save() {
      dispatch({ type: "saving" });
      try {
        await saveReleaseDraft(draft());
        onClose();
      } catch (cause) {
        dispatch({ type: "refused", message: message(cause) });
      }
    },
    /**
     * Saves, reads the saved commit's CI, then puts the question up. The
     * confirm does not save again: that would move the target to the branch
     * head, away from the commit the CI was read for.
     */
    async askPublish() {
      dispatch({ type: "saving" });
      let kept: Release;
      try {
        kept = await saveReleaseDraft(draft());
      } catch (cause) {
        dispatch({ type: "refused", message: message(cause) });
        return;
      }
      setSaved(kept);
      setChanged(false);
      dispatch({ type: "kept", release: kept });
      await ci.read(kept.id);
      dispatch({ type: "asking" });
    },
    notYet() {
      dispatch({ type: "notYet" });
    },
    async publish() {
      if (!saved) return;
      dispatch({ type: "saving" });
      try {
        const result = await publishRelease(saved.id);
        if (result.state === "published") {
          onPublished(result);
          return;
        }
        setSaved(result);
        dispatch({ type: "refused", message: result.publishError ?? "GitHub did not publish the release. Try again." });
      } catch (cause) {
        dispatch({ type: "refused", message: message(cause) });
      }
    },
    async remove() {
      if (!saved || !window.confirm(`Delete the draft release ${saved.version}?`)) return;
      dispatch({ type: "saving" });
      try {
        await deleteReleaseDraft(saved.id);
        onClose();
      } catch (cause) {
        dispatch({ type: "refused", message: message(cause) });
      }
    },
  };

  return { state, saved, changed, ci: ci.ci, checking: ci.checking, againCi: ci.again, actions };
}

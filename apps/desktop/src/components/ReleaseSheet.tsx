import { useId, useRef } from "react";
import type { Repo } from "../api";
import Icon from "../Icon";
import type { FormState } from "../releaseForm";
import type { Release } from "../releaseApi";
import { useModal } from "../useModal";
import { useReleaseSheet } from "../useReleaseSheet";
import { RichText } from "./prose";
import ReleaseNotesLine from "./ReleaseNotesLine";
import ReleaseTasks from "./ReleaseTasks";
import Select from "./Select";
import "./ReleaseSheet.css";

interface Props {
  milestoneId: string;
  /** The repositories a new release can be made on; at least one. */
  repos: Repo[];
  /** The saved release to open; null for a new one. */
  releaseId: string | null;
  onClose: () => void;
}

function title(state: FormState, saved: Release | null): string {
  if (!saved) return "New release";
  if (saved.state === "draft") return "Edit draft release";
  return [state.version, state.name, "published"].filter(Boolean).join(" · ");
}

/**
 * The New release sheet: a draft's version, tasks and notes on one repository.
 * The notes are the server's until the person writes in them; a published
 * release opens read-only.
 */
export default function ReleaseSheet({ milestoneId, repos, releaseId, onClose }: Props) {
  const ids = { version: useId(), name: useId(), target: useId(), title: useId() };
  const dialog = useRef<HTMLDialogElement>(null);
  const backdrop = useRef({ down: false, up: false });
  // Only a change made while the notes box has focus is the person's: the
  // editor also reports changes when it settles the server's text.
  const notesFocused = useRef(false);
  const { state, saved, changed, actions } = useReleaseSheet({ milestoneId, firstRepoId: repos[0]?.id ?? "", releaseId, onClose });
  const published = saved?.state === "published";
  const locked = published || state.busy;

  useModal(dialog);

  function dismiss() {
    if (state.busy) return;
    if (changed && !published && !window.confirm("Discard this release? What you changed will be lost.")) return;
    onClose();
  }

  return (
    <dialog
      ref={dialog}
      aria-labelledby={ids.title}
      className="settings-dialog rel-sheet"
      onCancel={(event) => {
        event.preventDefault();
        dismiss();
      }}
      onMouseDown={(event) => {
        backdrop.current = { down: event.target === event.currentTarget, up: false };
      }}
      onMouseUp={(event) => {
        backdrop.current.up = event.target === event.currentTarget;
      }}
      onClick={(event) => {
        const { down, up } = backdrop.current;
        backdrop.current = { down: false, up: false };
        if (down && up && event.target === event.currentTarget) dismiss();
      }}
    >
      <form
        className="settings-form"
        onSubmit={(event) => {
          event.preventDefault();
          if (!published && state.version.trim()) void actions.save();
        }}
      >
        <div className="settings-head">
          <h2 id={ids.title}>{title(state, saved)}</h2>
          {published ? null : (
            <button type="button" className="icon-btn" aria-label="Close" onClick={dismiss} disabled={state.busy}>
              <Icon name="close" size={14} />
            </button>
          )}
        </div>
        <div className="settings-content">
          <div className="new-milestone-pair">
            <div className="field">
              <label className="field-label" htmlFor={ids.version}>
                Version
              </label>
              <input
                id={ids.version}
                className="mono"
                required
                value={state.version}
                disabled={locked}
                onChange={(event) => actions.edit({ type: "version", text: event.target.value })}
              />
            </div>
            <div className="field">
              <label className="field-label" htmlFor={ids.name}>
                Name (optional)
              </label>
              <input
                id={ids.name}
                value={state.name}
                placeholder={state.version}
                disabled={locked}
                onChange={(event) => actions.edit({ type: "name", text: event.target.value })}
              />
            </div>
          </div>
          <ReleaseTasks tasks={state.tasks} leftOut={state.leftOut} onTick={actions.tick} disabled={locked} />
          <div
            className="field"
            onFocus={() => (notesFocused.current = true)}
            onBlur={() => (notesFocused.current = false)}
          >
            <span className="field-label">Release notes</span>
            <RichText
              value={state.notes ?? state.prefill}
              editable={!locked}
              onChange={(markdown) => {
                if (notesFocused.current) actions.edit({ type: "notes", markdown });
              }}
            />
          </div>
          {/* Outside the notes field: a press here must not count as focus in the notes box. */}
          {published ? null : (
            <ReleaseNotesLine writing={state.writing} touched={state.notes !== null} onAgain={actions.writeAgain} onReplace={actions.replaceNotes} />
          )}
          <div className="new-milestone-pair">
            {repos.length > 1 ? (
              <div className="field">
                <span className="field-label">Repository</span>
                <Select
                  label="Repository"
                  value={state.repoId}
                  disabled={locked || saved !== null}
                  options={repos.map((repo) => ({ value: repo.id, label: repo.name }))}
                  onChange={actions.repository}
                />
              </div>
            ) : null}
            <div className="field">
              <label className="field-label" htmlFor={ids.target}>
                Target branch or commit
              </label>
              <input
                id={ids.target}
                className="mono"
                value={state.target}
                disabled={locked}
                onChange={(event) => actions.target(event.target.value)}
              />
              {saved?.targetCommit ? (
                <span className="dim rel-sheet-fixed">
                  Fixed to <code>{saved.targetCommit.slice(0, 7)}</code>
                </span>
              ) : null}
            </div>
          </div>
          <label className="rel-sheet-check">
            <input
              type="checkbox"
              checked={state.prerelease}
              disabled={locked}
              onChange={(event) => actions.edit({ type: "prerelease", value: event.target.checked })}
            />
            Mark as a pre-release
          </label>
          {state.error ? (
            <p className="error" role="alert">
              {state.error}
            </p>
          ) : null}
        </div>
        <Footer saved={saved} busy={state.busy} canSave={state.version.trim() !== ""} onDismiss={dismiss} onDelete={() => void actions.remove()} />
      </form>
    </dialog>
  );
}

function Footer({
  saved,
  busy,
  canSave,
  onDismiss,
  onDelete,
}: {
  saved: Release | null;
  busy: boolean;
  canSave: boolean;
  onDismiss: () => void;
  onDelete: () => void;
}) {
  if (saved?.state === "published") {
    return (
      <div className="settings-actions">
        <button type="button" className="ghost" onClick={onDismiss}>
          Close
        </button>
        {saved.url ? (
          <a className="btn" href={saved.url} target="_blank" rel="noreferrer">
            View on GitHub
          </a>
        ) : null}
      </div>
    );
  }
  return (
    <div className="settings-actions">
      <button type="button" className="ghost" onClick={onDismiss} disabled={busy}>
        Cancel
      </button>
      {saved ? (
        <button type="button" className="danger" onClick={onDelete} disabled={busy}>
          Delete draft
        </button>
      ) : null}
      <button type="submit" className="primary" disabled={busy || !canSave}>
        {busy ? "Saving…" : "Save draft"}
      </button>
    </div>
  );
}

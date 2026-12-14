import { useId, useRef, type ReactNode } from "react";
import Icon from "../Icon";
import { releaseUrl } from "../releaseNotes";
import { useModal } from "../useModal";
import { MarkdownView } from "./prose";
import "./WhatsNewDialog.css";

/**
 * One release's notes in the app's standard dialog. The notes scroll inside
 * it; the buttons at its foot are the caller's.
 */
export function WhatsNewDialog({
  version,
  notes,
  note,
  footer,
  onClose,
}: {
  version: string;
  /** Markdown from the update file, shown as plain text from outside the app. */
  notes: string;
  /** A line above the buttons, such as why the update cannot install yet. */
  note?: string | null;
  footer: ReactNode;
  onClose: () => void;
}) {
  const title = useId();
  const dialog = useRef<HTMLDialogElement>(null);
  useModal(dialog);
  return (
    <dialog
      ref={dialog}
      aria-labelledby={title}
      className="settings-dialog"
      onCancel={(event) => {
        event.preventDefault();
        onClose();
      }}
    >
      <div className="settings-head">
        <h2 id={title}>What&apos;s new in {version}</h2>
        <button type="button" className="icon-btn" aria-label="Close" onClick={onClose}>
          <Icon name="close" size={14} />
        </button>
      </div>
      <div className="settings-content">
        <MarkdownView plain value={notes} />
      </div>
      {note ? <p className="whatsnew-note">{note}</p> : null}
      <div className="settings-actions">
        <a className="whatsnew-full" href={releaseUrl(version)} target="_blank" rel="noopener noreferrer">
          Full release notes
        </a>
        {footer}
      </div>
    </dialog>
  );
}

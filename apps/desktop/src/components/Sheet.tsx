import { useRef, type ReactNode } from "react";
import { useModal } from "../useModal";
import "./Sheet.css";

/**
 * A modal sheet that rises from the bottom of a phone's screen, named by its
 * title. Done, Escape and a tap on the dimmed backdrop each close it.
 */
export default function Sheet({ title, onClose, children }: { title: string; onClose: () => void; children: ReactNode }) {
  const dialog = useRef<HTMLDialogElement>(null);
  useModal(dialog);
  return (
    <dialog
      ref={dialog}
      className="bottom-sheet"
      aria-label={title}
      onCancel={(event) => {
        event.preventDefault();
        onClose();
      }}
      onClick={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <header className="bs-head">
        <span className="bs-title">{title}</span>
        <button type="button" className="linkbtn bs-done" onClick={onClose}>
          Done
        </button>
      </header>
      <div className="bs-body">{children}</div>
    </dialog>
  );
}

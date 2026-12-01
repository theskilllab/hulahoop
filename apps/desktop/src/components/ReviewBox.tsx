import { useEffect, useRef, useState } from "react";
import { plural } from "./TaskBits";

/** "What should change?": a note, or line comments, or both. */
export default function ReviewBox({
  pending,
  busy,
  onCancel,
  onSend,
}: {
  /** Pending line comments that go with the review. */
  pending: number;
  busy: boolean;
  onCancel: () => void;
  /** Resolves true once sent. */
  onSend: (note: string | null) => Promise<boolean>;
}) {
  const [note, setNote] = useState("");
  const [missing, setMissing] = useState(false);
  const box = useRef<HTMLTextAreaElement>(null);

  useEffect(() => {
    box.current?.focus();
  }, []);

  function send() {
    if (busy) return;
    if (!note.trim() && pending === 0) {
      setMissing(true);
      box.current?.focus();
      return;
    }
    setMissing(false);
    void onSend(note.trim() || null);
  }

  return (
    <div className="pr-fb">
      <label className="field-label" htmlFor="pr-fb-note">
        What should change?{" "}
        <span className="muted pr-fb-hint">
          {pending > 0
            ? `(${plural(pending, "line comment")} will be sent too)`
            : "(tip: click + beside a line to comment on it)"}
        </span>
      </label>
      <textarea
        id="pr-fb-note"
        ref={box}
        rows={2}
        value={note}
        aria-describedby={missing ? "pr-fb-err" : undefined}
        aria-invalid={missing || undefined}
        onChange={(event) => {
          setNote(event.target.value);
          if (event.target.value.trim()) setMissing(false);
        }}
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            event.preventDefault();
            onCancel();
          } else if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
            event.preventDefault();
            send();
          }
        }}
      />
      {missing ? (
        <p className="error" id="pr-fb-err" role="alert">
          Add a note, or comment on a line in the diff, so the change is clear.
        </p>
      ) : null}
      <span className="od-row pr-fb-actions">
        <button type="button" className="ghost" onClick={onCancel} disabled={busy}>
          Cancel
        </button>
        <button type="button" className="primary" onClick={send} disabled={busy}>
          {busy ? "Sending…" : "Send feedback"}
        </button>
      </span>
    </div>
  );
}

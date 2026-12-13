import { useEffect, useId, useRef, useState } from "react";
import { updateRoutine, type CreatedRoutine } from "../routineApi";
import "./LumiRoutineCard.css";

/**
 * What Save returned, kept while the loaded routine still has the schedule it
 * had when saving. Messages do not reload on every routine change, so the card
 * cannot wait for its prop; and a later change made elsewhere must win.
 */
interface Saved {
  from: string;
  schedule: string;
  at: string;
}

/** The time field that replaces the buttons while the time is being changed. */
function TimeEdit({
  routineId,
  at,
  onSaved,
  onCancel,
}: {
  routineId: string;
  at: string;
  onSaved: (routine: CreatedRoutine) => void;
  onCancel: () => void;
}) {
  const id = useId();
  const [value, setValue] = useState(at);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const fieldRef = useRef<HTMLInputElement | null>(null);
  useEffect(() => fieldRef.current?.focus(), []);

  async function save() {
    setSaving(true);
    setError(null);
    try {
      onSaved(await updateRoutine(routineId, { at: value }));
    } catch (cause) {
      setError(String(cause instanceof Error ? cause.message : cause));
      setSaving(false);
    }
  }

  return (
    <>
      <div className="as-rt-row">
        <label className="sr-only" htmlFor={id}>
          Time of day
        </label>
        <input ref={fieldRef} id={id} type="time" value={value} onChange={(event) => setValue(event.target.value)} />
        <button type="button" className="primary" disabled={saving || !value} onClick={() => void save()}>
          Save
        </button>
        <button type="button" className="secondary" onClick={onCancel}>
          Cancel
        </button>
      </div>
      {error ? (
        <p className="error" role="alert">
          {error}
        </p>
      ) : null}
    </>
  );
}

/** A routine Lumi created while answering: its schedule, Change time and Open routine. */
export default function LumiRoutineCard({
  routine,
  onOpenRoutine,
}: {
  routine: CreatedRoutine;
  onOpenRoutine: (id: string) => void;
}) {
  const [editing, setEditing] = useState(false);
  const [saved, setSaved] = useState<Saved | null>(null);

  if (routine.deleted) {
    return (
      <div className="as-rt">
        <span className="muted">That routine was deleted.</span>
      </div>
    );
  }

  const current = saved && saved.from === routine.schedule ? saved : routine;
  return (
    <div className="as-rt">
      <strong>“{routine.name}”</strong>
      <div className="muted as-fine">{current.schedule} · posts here</div>
      {editing ? (
        <TimeEdit
          routineId={routine.id}
          at={current.at}
          onSaved={(after) => {
            setSaved({ from: routine.schedule, schedule: after.schedule, at: after.at });
            setEditing(false);
          }}
          onCancel={() => setEditing(false)}
        />
      ) : (
        <div className="as-rt-row">
          <button type="button" className="secondary" onClick={() => setEditing(true)}>
            Change time
          </button>
          <button type="button" className="secondary" onClick={() => onOpenRoutine(routine.id)}>
            Open routine
          </button>
        </div>
      )}
    </div>
  );
}

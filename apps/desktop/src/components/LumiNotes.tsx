import { useCallback, useEffect, useState } from "react";
import { touches, useReloadOnChange } from "../changes";
import { forgetNote, loadMyNotes, type LumiNote } from "../notesApi";
import { Group, GroupNote } from "./GroupList";
import { fmtWhen } from "./TaskBits";
import "./LumiNotes.css";

const HEADING = "What Lumi remembers about you";

const EMPTY = "Nothing yet. Tell Lumi how you like things done and it will remember.";

const messageOf = (cause: unknown) => (cause instanceof Error ? cause.message : String(cause));

/**
 * Settings block listing the signed-in person's private notes in the workspace,
 * each with Remove. `grouped` draws it as a group of the phone's Settings.
 */
export default function LumiNotes({ workspaceId, grouped = false }: { workspaceId: string; grouped?: boolean }) {
  const [notes, setNotes] = useState<LumiNote[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [refused, setRefused] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState<string | null>(null);

  const reload = useCallback(
    () => loadMyNotes(workspaceId).then((loaded) => { setNotes(loaded); setError(null); }, (cause) => setError(messageOf(cause))),
    [workspaceId],
  );

  useEffect(() => {
    void reload();
  }, [reload]);
  useReloadOnChange(reload, (change) => touches(change, ["memories"]));

  async function remove(id: string) {
    setRefused((current) => {
      const next = { ...current };
      delete next[id];
      return next;
    });
    setBusy(id);
    try {
      await forgetNote(id);
      setNotes((current) => current?.filter((note) => note.id !== id) ?? null);
    } catch (cause) {
      setRefused((current) => ({ ...current, [id]: messageOf(cause) }));
    } finally {
      setBusy(null);
    }
  }

  const list = notes && notes.length > 0 && (
    <ul className="mem-list" aria-label={HEADING}>
      {notes.map((note) => (
        <li className="lumi-note" key={note.id}>
          <div className="lumi-note-head">
            <span className="chip">{note.kind}</span>
            <span className="lumi-note-title">{note.title}</span>
            <button type="button" className="secondary" disabled={busy === note.id}
              aria-label={`Remove ${note.title}`} onClick={() => void remove(note.id)}>Remove</button>
          </div>
          {note.body && <p className="lumi-note-body">{note.body}</p>}
          <span className="dim lumi-note-meta">
            {note.author === "lumi" ? "Saved by Lumi" : "Saved by you"} · {fmtWhen(note.updatedAt)}
          </span>
          {refused[note.id] && <p className="error" role="alert">{refused[note.id]}</p>}
        </li>
      ))}
    </ul>
  );

  if (grouped) {
    return (
      <Group title={HEADING}>
        {notes?.length === 0 && <GroupNote>{EMPTY}</GroupNote>}
        {list}
        {error && <GroupNote role="alert">{error}</GroupNote>}
      </Group>
    );
  }

  return (
    <div className="settings-block">
      <span className="field-label">{HEADING}</span>
      {notes?.length === 0 && <p className="dim small">{EMPTY}</p>}
      {list}
      {error && <p className="error" role="alert">{error}</p>}
    </div>
  );
}

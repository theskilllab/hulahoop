import { useId, useState } from "react";
import { addToolFolder, decideToolFolder, removeToolFolder, type ToolFolder } from "../toolFolders";
import "./ToolFolders.css";

const STATES: Record<string, { label: string; tone: string }> = {
  pending: { label: "Waiting for approval", tone: "warn" },
  approved: { label: "Approved", tone: "ok" },
  refused: { label: "Refused", tone: "bad" },
};

/**
 * The folders on the runner's machine a repository's runs may read. Closed, it
 * lists them; open (`editing`), an owner approves, refuses, removes or adds
 * one. Each action is saved at once, not with the dialog, and the list shows
 * what the server replied.
 */
export default function ToolFolders({
  repoId,
  folders: initial,
  editing,
}: {
  repoId: string;
  folders: ToolFolder[];
  editing: boolean;
}) {
  const [folders, setFolders] = useState(initial);
  const [error, setError] = useState<string | null>(null);

  async function act(action: () => Promise<ToolFolder[]>) {
    setError(null);
    try {
      setFolders(await action());
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    }
  }

  return (
    <div className="tool-folders">
      <span className="field-label">Tool folders</span>
      {folders.length === 0 ? <p className="pj-hint">None. A run asks for a folder it needs to read.</p> : null}
      <ul className="tool-folders-list">
        {folders.map((folder) => (
          <FolderRow key={folder.id} folder={folder} editing={editing} act={act} />
        ))}
      </ul>
      {editing ? <AddFolder onAdd={(path, onPath, why) => act(() => addToolFolder(repoId, path, onPath, why))} /> : null}
      {error ? (
        <p className="pj-hint" role="alert">
          {error}
        </p>
      ) : null}
    </div>
  );
}

/** Who asked for a folder and who decided it, as far as either is known. */
function provenance(folder: ToolFolder): string {
  const asked = folder.askedBy ? `Asked by ${folder.askedBy}${folder.issueKey ? ` in ${folder.issueKey}` : ""}` : "";
  const decided = folder.decidedBy ? `decided by ${folder.decidedBy}` : "";
  const text = [asked, decided].filter(Boolean).join(", ");
  return text.charAt(0).toUpperCase() + text.slice(1);
}

function FolderRow({
  folder,
  editing,
  act,
}: {
  folder: ToolFolder;
  editing: boolean;
  act: (action: () => Promise<ToolFolder[]>) => Promise<void>;
}) {
  const state = STATES[folder.state] ?? { label: folder.state, tone: "" };
  const who = provenance(folder);
  return (
    <li className="tool-folders-row">
      <div className="tool-folders-head">
        <span className="mono tool-folders-path">{folder.path}</span>
        <span className={`chip ${state.tone}`}>{state.label}</span>
      </div>
      {folder.onPath.length > 0 ? <span className="pj-hint">on PATH: {folder.onPath.join(", ")}</span> : null}
      {folder.why ? <span>{folder.why}</span> : null}
      {who ? <span className="pj-hint">{who}</span> : null}
      {editing ? (
        <div className="tool-folders-actions">
          {folder.state === "pending" ? (
            <>
              <button type="button" className="btn" onClick={() => void act(() => decideToolFolder(folder.id, true))}>
                Approve
              </button>
              <button type="button" className="btn" onClick={() => void act(() => decideToolFolder(folder.id, false))}>
                Refuse
              </button>
            </>
          ) : null}
          <button type="button" className="btn" onClick={() => void act(() => removeToolFolder(folder.id))}>
            Remove
          </button>
        </div>
      ) : null}
    </li>
  );
}

/** The lines of a text area that hold something, trimmed. */
function lines(text: string): string[] {
  return text
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean);
}

function AddFolder({ onAdd }: { onAdd: (path: string, onPath: string[], why: string) => Promise<void> }) {
  const ids = { path: useId(), onPath: useId(), why: useId() };
  const [path, setPath] = useState("");
  const [onPath, setOnPath] = useState("");
  const [why, setWhy] = useState("");

  async function add() {
    await onAdd(path.trim(), lines(onPath), why.trim());
    setPath("");
    setOnPath("");
    setWhy("");
  }

  return (
    <div className="tool-folders-add">
      <label className="field-label" htmlFor={ids.path}>
        Folder
      </label>
      <input id={ids.path} className="mono" value={path} onChange={(event) => setPath(event.target.value)} />
      <label className="field-label" htmlFor={ids.onPath}>
        Sub-folders on PATH
      </label>
      <textarea
        id={ids.onPath}
        className="mono"
        rows={2}
        value={onPath}
        onChange={(event) => setOnPath(event.target.value)}
      />
      <p className="pj-hint">One per line; a dot is the folder itself.</p>
      <label className="field-label" htmlFor={ids.why}>
        Why
      </label>
      <input id={ids.why} value={why} onChange={(event) => setWhy(event.target.value)} />
      <button type="button" className="btn" disabled={path.trim() === ""} onClick={() => void add()}>
        Add folder
      </button>
    </div>
  );
}

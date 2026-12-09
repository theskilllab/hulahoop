import { useRef, useState } from "react";
import { deleteArtifact, downloadArtifact, uploadArtifact, type Artifact } from "../api";
import { formatSize, typeLabel } from "../artifactBits";
import Icon from "../Icon";
import { fmtWhen } from "./TaskBits";

type Props = {
  artifacts: Artifact[];
  workspaceId: string;
  projectId: string | null;
  issueId: string;
  /** A file is being dragged over the task panel. */
  dragging: boolean;
  onOpen: (id: string) => void;
  onChanged: () => void | Promise<void>;
  onError: (message: string) => void;
};

const typeTone = (type: string) => (type === "plan" ? "info" : type === "report" ? "ok" : "");
const messageOf = (cause: unknown) => (cause instanceof Error ? cause.message : String(cause));

function sizeOf(artifact: Artifact): string | null {
  const { files } = artifact;
  if (!files.length) return null;
  const total = formatSize(files.reduce((sum, file) => sum + file.size, 0));
  return files.length === 1 ? total : `${files.length} files · ${total}`;
}

/**
 * A task's artifacts, uploads and an agent's documents alike. Files are added
 * with the picker or by dropping them on the section; each becomes an artifact
 * named after the file.
 */
export default function ArtifactsSection({ artifacts, workspaceId, projectId, issueId, dragging, onOpen, onChanged, onError }: Props) {
  const input = useRef<HTMLInputElement>(null);
  const [over, setOver] = useState(false);
  const [busy, setBusy] = useState(false);

  async function add(list: FileList | File[] | null) {
    const picked = list ? Array.from(list) : [];
    if (!picked.length) return;
    setBusy(true);
    try {
      for (const file of picked) {
        await uploadArtifact({ workspaceId, projectId, milestoneId: null, issueId, title: file.name, file });
      }
      await onChanged();
    } catch (cause) {
      onError(messageOf(cause));
    } finally {
      setBusy(false);
    }
  }

  async function remove(artifact: Artifact) {
    if (!window.confirm(`Delete ${artifact.title}? It is removed from this task and from Artifacts.`)) return;
    try {
      await deleteArtifact(artifact.id);
      await onChanged();
    } catch (cause) {
      onError(messageOf(cause));
    }
  }

  return (
    <section
      className={`tsec files${over ? " over" : ""}`}
      aria-labelledby="artifacts-head"
      onDragOver={(event) => {
        if (!event.dataTransfer.types.includes("Files")) return;
        event.preventDefault();
        setOver(true);
      }}
      onDragLeave={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setOver(false);
      }}
      onDrop={(event) => {
        if (!event.dataTransfer.files.length) return;
        event.preventDefault();
        setOver(false);
        void add(event.dataTransfer.files);
      }}
    >
      <div className="tsec-head">
        <h3 id="artifacts-head">
          Artifacts <span className="dim">· {artifacts.length}</span>
        </h3>
        <button type="button" className="ghost small-btn" onClick={() => input.current?.click()} disabled={busy}>
          <Icon name="plus" size={12} />
          {busy ? "Uploading…" : "Add files"}
        </button>
        <input
          ref={input}
          type="file"
          multiple
          hidden
          onChange={(event) => {
            void add(event.target.files);
            event.target.value = "";
          }}
        />
      </div>
      {artifacts.length ? (
        <ul className="file-list">
          {artifacts.map((artifact) => (
            <ArtifactRow key={artifact.id} artifact={artifact} onOpen={onOpen} onDelete={remove} onError={onError} />
          ))}
        </ul>
      ) : null}
      {artifacts.length === 0 || dragging ? <p className="file-drop">Drop files here, or use Add files</p> : null}
    </section>
  );
}

function ArtifactRow({
  artifact,
  onOpen,
  onDelete,
  onError,
}: {
  artifact: Artifact;
  onOpen: (id: string) => void;
  onDelete: (artifact: Artifact) => void;
  onError: (message: string) => void;
}) {
  const size = sizeOf(artifact);
  const only = artifact.files.length === 1 ? artifact.files[0] : null;
  return (
    <li>
      <div className="file-row">
        <button type="button" className="file-name" title={artifact.title} onClick={() => onOpen(artifact.id)}>
          <Icon name="file" size={13} />
          <span className="truncate">{artifact.title}</span>
        </button>
        {size ? <span className="dim small">{size}</span> : null}
        <span className={`chip ${typeTone(artifact.type)}`}>{typeLabel(artifact.type)}</span>
        <span className="dim small">{fmtWhen(artifact.updatedAt)}</span>
        {only ? (
          <button type="button" className="icon-btn" aria-label={`Download ${artifact.title}`} title="Download" onClick={() => void downloadArtifact(only).catch((cause) => onError(messageOf(cause)))}>
            <Icon name="download" size={13} />
          </button>
        ) : null}
        <button type="button" className="icon-btn" aria-label={`Delete ${artifact.title}`} title="Delete" onClick={() => onDelete(artifact)}>
          <Icon name="trash" size={13} />
        </button>
      </div>
    </li>
  );
}

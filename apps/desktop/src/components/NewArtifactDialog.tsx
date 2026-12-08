import { useId, useRef, useState, type DragEvent, type FormEvent, type KeyboardEvent } from "react";
import { createArtifact, PartialArtifactError, type Artifact, type IssueSummary, type Milestone, type Project } from "../api";
import { ARTIFACT_TYPES, formatSize, MAX_FILE_BYTES, ownerIds, ownerOptions } from "../artifactBits";
import Icon from "../Icon";
import { RichText } from "./prose";
import Select from "./Select";
import { useModal } from "../useModal";
import "./NewArtifactDialog.css";

const PLAN_TEMPLATE = "## Goal\n\n## Steps\n\n## Risks\n";
const carriesFiles = (event: DragEvent) => event.dataTransfer.types.includes("Files");
const LIMIT_MB = MAX_FILE_BYTES / 1024 / 1024;

/** Says in one sentence which files were too large to add. */
function refusal(names: string[]): string {
  const one = names.length === 1;
  return `${names.join(", ")} ${one ? "is" : "are"} over the ${LIMIT_MB} MB limit and ${one ? "was" : "were"} not added.`;
}

/**
 * The one New artifact dialog every entry point opens. Files are dropped or
 * chosen; a title or at least one file is required. `preset` fixes what it belongs to.
 */
export default function NewArtifactDialog({
  workspaceId,
  issues,
  milestones,
  preset,
  onCreated,
  onClose,
  onToast,
}: {
  workspaceId: string;
  projects: Project[];
  milestones: Milestone[];
  issues: IssueSummary[];
  preset?: { issueId?: string; milestoneId?: string };
  onCreated: (artifact: Artifact) => void | Promise<void>;
  onClose: () => void;
  onToast: (text: string, bad?: boolean) => void;
}) {
  const titleId = useId();
  const dialog = useRef<HTMLDialogElement>(null);
  const picker = useRef<HTMLInputElement>(null);
  const options = ownerOptions(issues, milestones);
  const [title, setTitle] = useState("");
  const [type, setType] = useState<Artifact["type"]>("plan");
  const [owner, setOwner] = useState(
    preset?.issueId ? `issue:${preset.issueId}` : preset?.milestoneId ? `milestone:${preset.milestoneId}` : (options[0]?.value ?? ""),
  );
  const [content, setContent] = useState("");
  const [files, setFiles] = useState<File[]>([]);
  const [refused, setRefused] = useState<string[]>([]);
  const [over, setOver] = useState(false);
  const [invalid, setInvalid] = useState(false);
  const [busy, setBusy] = useState(false);

  useModal(dialog);

  function take(list: FileList | File[]) {
    const all = Array.from(list);
    const accepted = all.filter((file) => file.size <= MAX_FILE_BYTES);
    setRefused(all.filter((file) => file.size > MAX_FILE_BYTES).map((file) => file.name));
    if (!accepted.length) return;
    setFiles((current) => [...current, ...accepted]);
    if (type === "plan" && !content.trim()) setType("file");
  }

  function submit(event: FormEvent) {
    event.preventDefault();
    void create();
  }

  // The web view raises no `cancel` for an Escape the editor takes, so the
  // dialog closes on the key itself. No `defaultPrevented` guard: ProseMirror
  // marks every Escape handled.
  function onKeyDown(event: KeyboardEvent) {
    if (event.key === "Escape" && !event.nativeEvent.isComposing) {
      event.preventDefault();
      onClose();
    }
  }

  async function create() {
    if (busy) return;
    const name = title.trim() || files[0]?.name.replace(/\.[^.]+$/, "") || "";
    if (!name) {
      setInvalid(true);
      return;
    }
    setBusy(true);
    try {
      const body = type === "plan" && !content.trim() && !files.length ? PLAN_TEMPLATE : content;
      const artifact = await createArtifact({ workspaceId, title: name, type, content: body, ...ownerIds(owner), files });
      const owned = options.find((option) => option.value === owner)?.label ?? "";
      onToast(`Saved to Artifacts, ${owned.split(" · ")[0]}`, false);
      await onCreated(artifact);
      onClose();
    } catch (cause) {
      // The artifact exists already; retrying here would make a second one.
      // Open it so the missing files can be added from there.
      if (cause instanceof PartialArtifactError) {
        onToast(`Saved, but some files failed to upload: ${cause.message}`, true);
        await onCreated(cause.artifact);
        onClose();
        return;
      }
      onToast(String(cause instanceof Error ? cause.message : cause), true);
      setBusy(false);
    }
  }

  return (
    <dialog
      ref={dialog}
      aria-labelledby="new-artifact-title"
      className={`settings-dialog new-artifact-dialog${over ? " drop" : ""}`}
      onKeyDown={onKeyDown}
      onCancel={(event) => {
        event.preventDefault();
        onClose();
      }}
      onDragOver={(event) => {
        if (!carriesFiles(event)) return;
        event.preventDefault();
        setOver(true);
      }}
      onDragLeave={() => setOver(false)}
      onDrop={(event) => {
        if (!carriesFiles(event)) return;
        event.preventDefault();
        setOver(false);
        take(event.dataTransfer.files);
      }}
    >
      <form className="settings-form" onSubmit={submit}>
        <div className="settings-head">
          <h2 id="new-artifact-title">New artifact</h2>
        </div>
        <div className="settings-content">
          <div className="field">
            <label className="field-label" htmlFor={titleId}>
              Title <span aria-hidden="true">*</span>
            </label>
            <input
              id={titleId}
              type="text"
              autoFocus
              value={title}
              placeholder="Release plan"
              aria-invalid={invalid}
              onChange={(event) => {
                setTitle(event.target.value);
                setInvalid(false);
              }}
            />
            {invalid ? <p className="error" role="alert">Give the artifact a title, or attach a file.</p> : null}
          </div>
          <div className="new-milestone-pair">
            <div className="field">
              <span className="field-label">Type</span>
              <Select label="Type" value={type} options={ARTIFACT_TYPES} onChange={(next) => setType(next as Artifact["type"])} />
            </div>
            <div className="field">
              <span className="field-label">
                Belongs to <span aria-hidden="true">*</span>
              </span>
              <Select label="Belongs to" value={owner} options={options} onChange={setOwner} />
            </div>
          </div>
          <div className="field">
            <span className="field-label">Content (optional)</span>
            <RichText
              value={content}
              onChange={setContent}
              ariaLabel="Content"
              placeholder="Leave empty to start from a template. Drop files anywhere in this window, or use Choose files."
              onSubmit={() => void create()}
            />
          </div>
          <button type="button" className="link new-artifact-choose" onClick={() => picker.current?.click()} disabled={busy}>
            Choose files
          </button>
          <input
            ref={picker}
            type="file"
            multiple
            hidden
            tabIndex={-1}
            aria-hidden="true"
            onChange={(event) => {
              take(event.target.files ?? []);
              // Cleared, so picking the same file again still reports a change.
              event.target.value = "";
            }}
          />
          {refused.length ? (
            <p className="error" role="alert">
              {refusal(refused)}
            </p>
          ) : null}
          {files.length ? (
            <ul className="new-task-files" aria-label="Files to attach">
              {files.map((file, index) => (
                <li key={`${file.name}-${index}`}>
                  <Icon name="clip" size={12} />
                  <span className="truncate">{file.name}</span>
                  <span className="muted">{formatSize(file.size)}</span>
                  <button
                    type="button"
                    className="icon-btn"
                    aria-label={`Remove ${file.name}`}
                    onClick={() => setFiles((current) => current.filter((_, at) => at !== index))}
                  >
                    <Icon name="close" size={12} />
                  </button>
                </li>
              ))}
            </ul>
          ) : null}
        </div>
        <div className="settings-actions">
          <button type="button" className="ghost" onClick={onClose} disabled={busy}>
            Cancel
          </button>
          <button type="submit" className="primary" disabled={busy}>
            Create artifact
          </button>
        </div>
      </form>
    </dialog>
  );
}

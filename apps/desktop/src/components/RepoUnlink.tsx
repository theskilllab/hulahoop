import Icon from "../Icon";
import "./RepoUnlink.css";

/**
 * The unlink icon of a repository row. With the server's `refusal` it stays
 * focusable and shows the reason, but does nothing: `aria-disabled`, not
 * `disabled`, because WebKit shows no tooltip on a disabled button and drops
 * it from the tab order, which would hide the reason.
 */
export function UnlinkButton({
  name,
  refusal,
  onUnlink,
}: {
  name: string;
  /** Why the server would refuse; null or absent when it would unlink. */
  refusal?: string | null;
  onUnlink: () => void;
}) {
  if (refusal) {
    return (
      <button type="button" className="icon-btn repo-unlink" aria-disabled="true" title={refusal} aria-label={`Cannot unlink ${name}: ${refusal}`}>
        <Icon name="close" size={12} />
      </button>
    );
  }
  return (
    <button type="button" className="icon-btn repo-unlink" aria-label={`Unlink ${name}`} onClick={onUnlink}>
      <Icon name="close" size={12} />
    </button>
  );
}

/** The row of a repository unlinked in this dialog: nothing happens until Save, and Undo puts it back. */
export function RemovedRepo({ name, onUndo }: { name: string; onUndo: () => void }) {
  return (
    <div className="pj-repo-row">
      <Icon name="branch" size={13} />
      <span className="repo-unlink-name mono truncate">{name}</span>
      <span className="pj-hint">Unlinked when you save</span>
      <button type="button" className="link" aria-label={`Undo unlinking ${name}`} onClick={onUndo}>
        Undo
      </button>
    </div>
  );
}

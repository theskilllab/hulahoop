import type { Workspace } from "../api";
import Sheet from "../components/Sheet";
import { useWorkspaceForm } from "./workspaceForm";

/**
 * The phone's Workspace settings: the Mac's form in a sheet with Cancel and
 * Save. It is mounted only while open, so Cancel discards what was typed; a
 * running save keeps it open, as the Mac's dialog does.
 */
export default function WorkspaceSheet({ workspace, onChanged, onClose }: {
  workspace: Workspace;
  onChanged: () => Promise<void>;
  onClose: () => void;
}) {
  const form = useWorkspaceForm(workspace, onChanged, onClose);
  return (
    <Sheet title="Workspace settings" close="Cancel" onClose={() => { if (!form.busy) onClose(); }}>
      {form.fields}
      {form.error && <p className="error" role="alert">{form.error}</p>}
      <button type="button" className="primary" disabled={!form.canSave} onClick={() => void form.save()}>Save</button>
    </Sheet>
  );
}

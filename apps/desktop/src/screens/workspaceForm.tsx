import { useEffect, useState, type ReactNode } from "react";
import { loadModels, setWorkspaceLumi, updateWorkspace, type ModelOption, type Workspace } from "../api";
import TimeZoneField from "../components/TimeZoneField";
import { setWorkspaceTimeZone } from "../routineApi";
import Members from "./Members";

/** The Workspace settings form as its fields and its Save, for whichever frame shows it. */
export interface WorkspaceForm {
  fields: ReactNode;
  error: string | null;
  busy: boolean;
  canSave: boolean;
  save: () => Promise<void>;
}

/**
 * The Workspace settings form, shared by the Mac's Settings dialog and the
 * phone's Workspace sheet so that it exists once. `save` stores what changed,
 * reloads through `onChanged` and closes through `onClose`.
 */
export function useWorkspaceForm(workspace: Workspace, onChanged: () => Promise<void>, onClose: () => void): WorkspaceForm {
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [wsName, setWsName] = useState(workspace.name);
  const [wsPrefix, setWsPrefix] = useState(workspace.defaultPrefix);
  const [lumiHarness, setLumiHarness] = useState(workspace.lumiHarness ?? "pi");
  const [lumiModel, setLumiModel] = useState(workspace.lumiModel ?? "");
  const [lumiModels, setLumiModels] = useState<ModelOption[]>([]);
  const [timeZone, setTimeZone] = useState(workspace.timeZone);

  useEffect(() => {
    let live = true;
    loadModels(lumiHarness)
      .then((models) => {
        if (!live) return;
        setLumiModels(models);
        // A model saved for another harness is foreign to this catalogue; the
        // first entry is a real choice, the stale id is a guaranteed failure.
        setLumiModel((current) =>
          models.length && !models.some((model) => model.id === current) ? models[0].id : current,
        );
      })
      .catch(() => { if (live) setLumiModels([]); });
    return () => { live = false; };
  }, [lumiHarness]);

  async function save() {
    setBusy(true);
    setError(null);
    try {
      if (wsName.trim() !== workspace.name || wsPrefix.trim() !== workspace.defaultPrefix) {
        await updateWorkspace(workspace.id, wsName.trim(), wsPrefix.trim());
      }
      if (lumiHarness !== (workspace.lumiHarness ?? "pi") || lumiModel.trim() !== (workspace.lumiModel ?? "")) {
        await setWorkspaceLumi(workspace.id, lumiHarness, lumiModel.trim());
      }
      if (timeZone && timeZone !== workspace.timeZone) {
        await setWorkspaceTimeZone(workspace.id, timeZone);
      }
      await onChanged();
      onClose();
    } catch (cause) {
      await onChanged().catch(() => undefined);
      setError(`Some settings may have saved. ${String(cause instanceof Error ? cause.message : cause)}`);
    } finally {
      setBusy(false);
    }
  }

  const lumiChanged = lumiHarness !== (workspace.lumiHarness ?? "pi") || lumiModel !== (workspace.lumiModel ?? "");
  const canSave = !busy && Boolean(wsName.trim()) && !(lumiChanged && !lumiModel.trim());

  const fields = (
    <>
      <div className="settings-block">
        <div className="row">
          <label className="field fill"><span className="field-label">Workspace name</span>
            <input type="text" value={wsName} onChange={(event) => setWsName(event.target.value)} /></label>
          <label className="field"><span className="field-label">Issue prefix</span>
            <input type="text" className="narrow-input" maxLength={5} value={wsPrefix}
              onChange={(event) => setWsPrefix(event.target.value.toUpperCase())} /></label>
        </div>
        <p className="dim small">Tasks without a project use {workspace.defaultPrefix}-1, {workspace.defaultPrefix}-2…</p>
      </div>
      <Members workspaceId={workspace.id} />
      <div className="settings-block">
        <span className="field-label">Lumi</span>
        <div className="grid-2">
          <label><span>Harness</span><select value={lumiHarness} onChange={(event) => {
            const next = event.target.value;
            setLumiHarness(next);
            setLumiModel(next === (workspace.lumiHarness ?? "pi") ? (workspace.lumiModel ?? "") : "");
          }}>
            <option value="pi">Pi</option><option value="claude_code">Claude Code</option>
            <option value="fake">Fake (development)</option>
          </select></label>
          <label><span>Model</span>{lumiModels.length ? (
            <select value={lumiModel} onChange={(event) => setLumiModel(event.target.value)}>
              {!lumiModels.some((model) => model.id === lumiModel) && (
                <option value={lumiModel}>{lumiModel || "Choose a model"}</option>
              )}
              {lumiModels.map((model) => <option key={model.id} value={model.id}>{model.label}</option>)}
            </select>
          ) : <input type="text" value={lumiModel} placeholder="model id" onChange={(event) => setLumiModel(event.target.value)} />}</label>
        </div>
        <p className="dim small">Choose the harness and model for Ask Lumi. Changes to tasks still require your approval.</p>
      </div>
      <TimeZoneField value={timeZone} saved={workspace.timeZone} onChange={setTimeZone} />
    </>
  );

  return { fields, error, busy, canSave, save };
}

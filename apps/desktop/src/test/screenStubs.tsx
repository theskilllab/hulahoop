import { useEffect } from "react";

/** A stand-in screen that renders only a test id. */
export const stub = (name: string) =>
  function Stub() {
    return <div data-testid={`screen-${name}`} />;
  };

/** A stand-in screen that honours a create request the way the real ones must. */
export function creating(name: string) {
  return function Screen({ createRequested, onCreateHandled }: { createRequested?: boolean; onCreateHandled?: () => void }) {
    useEffect(() => {
      if (createRequested) onCreateHandled?.();
    }, [createRequested, onCreateHandled]);
    return <div data-testid={`screen-${name}`} data-create={createRequested ? "yes" : "no"} />;
  };
}

/**
 * A stand-in Lumi panel that shows whether it is open and which message it is
 * asked to show, and opens routine r2 as a routine card's Open routine does.
 */
export function LumiStub({
  open,
  focusMessage,
  onOpenRoutine,
}: {
  open: boolean;
  focusMessage?: string | null;
  onOpenRoutine?: (id: string) => void;
}) {
  return (
    <div data-testid="lumi" data-open={open ? "yes" : "no"} data-focus={focusMessage ?? ""}>
      <button onClick={() => onOpenRoutine?.("r2")}>Open routine r2</button>
    </div>
  );
}

/** A stand-in Settings sheet that shows the tab it opened on and whether it offers the Workspace tab. */
export function SettingsProbe({ initialTab, workspaceTab }: { initialTab: string; workspaceTab?: boolean }) {
  return <div data-testid="screen-settings" data-initial-tab={initialTab} data-workspace-tab={workspaceTab === false ? "no" : "yes"} />;
}

/** A stand-in for the phone's Settings screen, with its Sign out. */
export function PhoneSettingsProbe({ onSignOut }: { onSignOut: () => void }) {
  return (
    <div data-testid="screen-settings" data-phone-settings="yes">
      <button type="button" onClick={onSignOut}>Sign out</button>
    </div>
  );
}

/**
 * A stand-in Lumi panel whose first button asks for Workspace settings, as
 * Lumi's own settings link does. It shows whether it is open and the screen
 * its Back names (`data-back`, empty without one), and its other buttons
 * open and close it and open a task, a routine and an artifact as Lumi's
 * sources and cards do.
 */
export function LumiSettingsStub({
  open,
  back,
  onToggle,
  onOpenSettings,
  onOpenIssue,
  onOpenRoutine,
  onOpenArtifact,
}: {
  open?: boolean;
  back?: string;
  onToggle?: (open: boolean) => void;
  onOpenSettings?: () => void;
  onOpenIssue?: (id: string) => void;
  onOpenRoutine?: (id: string) => void;
  onOpenArtifact?: (id: string) => void;
}) {
  return (
    <div data-testid="lumi" data-open={open ? "yes" : "no"} data-back={back ?? ""}>
      <button onClick={() => onOpenSettings?.()}>Lumi settings</button>
      <button onClick={() => onToggle?.(true)}>Lumi open</button>
      <button onClick={() => onToggle?.(false)}>Lumi back</button>
      <button onClick={() => onOpenIssue?.("t1")}>Lumi opens task t1</button>
      <button onClick={() => onOpenRoutine?.("r2")}>Lumi opens routine r2</button>
      <button onClick={() => onOpenArtifact?.("a1")}>Lumi opens artifact a1</button>
    </div>
  );
}

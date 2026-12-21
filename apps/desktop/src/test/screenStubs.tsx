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

/** A stand-in screen with a link that asks for Settings, as Inbox's and Pull requests' do. */
export function linkingSettings(name: string) {
  return function Screen({ onOpenSettings }: { onOpenSettings?: () => void }) {
    return (
      <div data-testid={`screen-${name}`}>
        <button type="button" onClick={() => onOpenSettings?.()}>Settings link on {name}</button>
      </div>
    );
  };
}

/** A stand-in Routines screen whose button opens a report in Lumi, as a run's Open report does. */
export function RoutinesReportStub({ onOpenReport }: { onOpenReport?: (messageId: string) => void }) {
  return (
    <div data-testid="screen-routines">
      <button type="button" onClick={() => onOpenReport?.("m7")}>Open report m7</button>
    </div>
  );
}

/** A stand-in workspace menu with its Settings item. */
export function WorkspaceMenuStub({ onSettings }: { onSettings?: () => void }) {
  return (
    <div data-testid="workspace-menu">
      <button type="button" onClick={() => onSettings?.()}>Workspace menu Settings</button>
    </div>
  );
}

/** A stand-in for the Settings dialog, which holds the Workspace tab. */
export function SettingsDialogProbe({ initialTab }: { initialTab: string }) {
  return <div data-testid="settings-dialog" data-initial-tab={initialTab} />;
}

/** A stand-in for PhoneSettings that shows whether it was drawn as the tablet's screen. */
export function TabletSettingsProbe({ tablet, onSignOut }: { tablet?: boolean; onSignOut: () => void }) {
  return (
    <div data-testid="screen-settings" data-tablet={tablet ? "yes" : "no"}>
      <button type="button" onClick={onSignOut}>Sign out</button>
    </div>
  );
}

/**
 * A stand-in Lumi for the tablet: as the real one, closed it is the pill
 * unless it is a screen, and then it draws nothing. Open, it shows whether it
 * is a screen, whether it was given a settings link, the message it is asked
 * to show and what it is told the person looks at; its buttons ask for
 * settings and open a task. It reports four unread reports through
 * `onUnread`.
 */
export function LumiScreenStub({
  open,
  screen,
  back,
  context,
  focusMessage,
  onToggle,
  onOpenSettings,
  onOpenIssue,
  onUnread,
}: {
  open?: boolean;
  screen?: boolean;
  back?: string;
  context?: string;
  focusMessage?: string | null;
  onToggle?: (open: boolean) => void;
  onOpenSettings?: () => void;
  onOpenIssue?: (id: string) => void;
  onUnread?: (count: number) => void;
}) {
  useEffect(() => {
    onUnread?.(4);
  }, [onUnread]);
  if (!open && screen) return null;
  if (!open) {
    return (
      <button type="button" className="as-pill" onClick={() => onToggle?.(true)}>
        Lumi pill
      </button>
    );
  }
  return (
    <div
      data-testid="lumi"
      data-screen={screen ? "yes" : "no"}
      data-back={back ?? ""}
      data-settings-link={onOpenSettings ? "yes" : "no"}
      data-focus={focusMessage ?? ""}
      data-context={context ?? ""}
    >
      <button type="button" onClick={() => onOpenSettings?.()}>Lumi settings</button>
      <button type="button" onClick={() => onOpenIssue?.("t1")}>Lumi opens task t1</button>
    </div>
  );
}

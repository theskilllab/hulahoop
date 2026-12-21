import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import type { IssueSummary } from "./api";
import {
  deviceToken,
  hasRunningTask,
  loadPushPlugin,
  permissionGranted,
  PUSH_ASKED_KEY,
  pushEnvironment,
  pushStep,
  registerDevice,
  registrationBody,
  tapTarget,
  type Tap,
  type TapTarget,
} from "./push";
import { isMobileShell } from "./shell";
import { onSoundsChange, soundsOn } from "./sounds";

interface Props {
  /** The workspace whose list `issues` is; null while connecting, signed out or switching. */
  workspaceId: string | null;
  issues: IssueSummary[];
  /** Called with where a tapped notification leads. */
  onOpen: (target: TapTarget) => void;
}

/**
 * Push notifications under the mobile shell: registers the device for the
 * workspace on screen, asks for permission the first time a task runs, and
 * routes a tapped notification once the list is loaded. `openId` is the Inbox
 * item a tap asked for, until `opened` says it was shown. Outside the mobile
 * shell it does nothing and never loads the plugin.
 */
export function usePush({ workspaceId, issues, onOpen }: Props): { openId: string | null; opened: () => void } {
  const { pending, clear } = useTapListener();
  const [openId, setOpenId] = useState<string | null>(null);
  const onOpenNow = useRef(onOpen);

  useEffect(() => {
    onOpenNow.current = onOpen;
  }, [onOpen]);

  useEffect(() => {
    if (!pending || !workspaceId) return;
    clear();
    // Not dropped when the list changes meanwhile: the tap is already cleared, so this is its only route.
    void tapTarget(pending, issues).then((target) => {
      if (!target) return;
      if (target.view === "inbox") setOpenId(target.openId);
      onOpenNow.current(target);
    });
  }, [pending, clear, workspaceId, issues]);

  useRegistration(workspaceId, hasRunningTask(issues));

  const opened = useCallback(() => setOpenId(null), []);
  return { openId, opened };
}

/** The tap waiting to be routed, listened for from the first render so a tap that started the app is kept. */
function useTapListener(): { pending: Tap | null; clear: () => void } {
  const [pending, setPending] = useState<Tap | null>(null);

  useEffect(() => {
    if (!isMobileShell()) return;
    let gone = false;
    let stop: (() => void) | null = null;
    void loadPushPlugin()
      .then((push) => push?.onNotificationClicked(setPending))
      .then((listener) => {
        if (!listener) return;
        stop = () => void listener.unregister();
        if (gone) stop();
      })
      .catch(() => undefined);
    return () => {
      gone = true;
      stop?.();
    };
  }, []);

  const clear = useCallback(() => setPending(null), []);
  return { pending, clear };
}

/**
 * Sends the device to the server whenever the workspace, the token or the
 * Sounds switch changes, and only a body the server has not accepted already.
 * The plugin and the shell are asked again on every run, so a new token is
 * picked up; a result that arrives after the inputs changed is dropped.
 */
function useRegistration(workspaceId: string | null, running: boolean): void {
  const sound = useSyncExternalStore(onSoundsChange, soundsOn);
  const accepted = useRef<string | null>(null);

  useEffect(() => {
    if (!isMobileShell()) return;
    if (!workspaceId) {
      // Forgotten on sign-out and while switching, so the next sign-in registers again.
      accepted.current = null;
      return;
    }
    let stale = false;
    void (async () => {
      const push = await loadPushPlugin();
      if (!push || stale) return;
      const asked = localStorage.getItem(PUSH_ASKED_KEY) !== null;
      const step = pushStep({ granted: await permissionGranted(push), asked, running });
      if (step === "nothing" || stale) return;
      const [token, environment] = await Promise.all([deviceToken(push, step), pushEnvironment()]);
      if (!token || stale) return;
      const body = registrationBody({ workspace: workspaceId, token, environment, sound });
      const key = JSON.stringify(body);
      if (key === accepted.current) return;
      if ((await registerDevice(body)) && !stale) accepted.current = key;
    })();
    return () => {
      stale = true;
    };
  }, [workspaceId, running, sound]);
}

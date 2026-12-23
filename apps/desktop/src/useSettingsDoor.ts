import { useCallback, useEffect, useRef, useState, type Dispatch, type SetStateAction } from "react";
import type { View } from "./appView";

type SettingsTab = "personal" | "workspace";

interface Args {
  tablet: boolean;
  /** The device shows the workspace tab of Settings. */
  workspaceSettings: boolean;
  setPalette: Dispatch<SetStateAction<boolean>>;
  setView: Dispatch<SetStateAction<View>>;
}

/** Opens and closes Settings: a dialog on the Mac and the phone, a screen on a tablet. */
export function useSettingsDoor({ tablet, workspaceSettings, setPalette, setView }: Args): {
  settingsTab: SettingsTab | null;
  setSettingsTab: Dispatch<SetStateAction<SettingsTab | null>>;
  openSettings: (tab?: SettingsTab) => void;
  openPersonalSettings: () => void;
  closeSettings: () => void;
} {
  const [settingsTab, setSettingsTab] = useState<SettingsTab | null>(null);
  const settingsReturnFocus = useRef<HTMLElement | null>(null);
  const openSettings = useCallback((tab: SettingsTab = "personal") => {
    settingsReturnFocus.current = document.activeElement as HTMLElement | null;
    setPalette(false);
    // A tablet's Settings is a screen with the personal settings only, whatever tab was asked for.
    if (tablet) return setView({ name: "settings" });
    setSettingsTab(workspaceSettings ? tab : "personal");
  }, [tablet, workspaceSettings, setPalette, setView]);

  // Settings opened at a phone width stays open as the tablet's screen, so the dialog never mounts there.
  useEffect(() => {
    if (!tablet || !settingsTab) return;
    setSettingsTab(null);
    setView({ name: "settings" });
  }, [tablet, settingsTab, setView]);
  const openPersonalSettings = useCallback(() => openSettings("personal"), [openSettings]);
  const closeSettings = () => {
    setSettingsTab(null);
    requestAnimationFrame(() => {
      const target = settingsReturnFocus.current;
      if (target?.isConnected) target.focus();
      else document.querySelector<HTMLButtonElement>(".ws-btn")?.focus();
    });
  };

  return { settingsTab, setSettingsTab, openSettings, openPersonalSettings, closeSettings };
}

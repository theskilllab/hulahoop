import { useEffect, useRef, type Dispatch, type SetStateAction } from "react";
import type { Workspace } from "./api";
import { commandForKey, GO_VIEWS, hasShell, syncThemeMenu, type MenuCommand } from "./menu";
import { statusTarget } from "./statusMenu";
import { applyTheme, THEMES } from "./theme";
import type { View } from "./appView";

/** Where the Go menu can take the person. */
const GO_TARGETS: ReadonlySet<string> = new Set([...GO_VIEWS, "skills", "routines", "workflow", "connectors"]);

/** True when a key press belongs to a field the person is typing in. */
function isTyping(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  return Boolean(target.closest("input, textarea, select, [contenteditable='true'], [contenteditable='']")) || target.isContentEditable;
}

interface Args {
  workspace: Workspace | null;
  connected: boolean;
  viewName: View["name"];
  settingsTab: "personal" | "workspace" | null;
  tablet: boolean;
  toggleFold: () => void;
  toggleRail: () => void;
  openSettings: () => void;
  showLumi: () => void;
  setPalette: Dispatch<SetStateAction<boolean>>;
  setLumi: Dispatch<SetStateAction<boolean>>;
  setCreatingTask: Dispatch<SetStateAction<boolean>>;
  setAgentFocus: Dispatch<SetStateAction<{ id: string; tab: "diff" | "tx" } | null>>;
  setView: Dispatch<SetStateAction<View>>;
  setNewArtifact: Dispatch<SetStateAction<{ issueId?: string; milestoneId?: string } | null>>;
  setPendingCreate: Dispatch<SetStateAction<"project" | "milestone" | null>>;
}

/** Runs the menu bar's commands, the Theme submenu and the keyboard shortcuts of a browser tab. */
export function useCommands({
  workspace,
  connected,
  viewName,
  settingsTab,
  tablet,
  toggleFold,
  toggleRail,
  openSettings,
  showLumi,
  setPalette,
  setLumi,
  setCreatingTask,
  setAgentFocus,
  setView,
  setNewArtifact,
  setPendingCreate,
}: Args): void {
  /**
   * Every menu command, from the native menu or its shortcut in a browser tab.
   * A theme always applies; the rest wait for the workspace, and while Settings
   * is open nothing else changes. New and Go also wait for an open dialog.
   */
  const runCommand = (id: MenuCommand) => {
    if (id.startsWith("theme:")) {
      const theme = id.slice("theme:".length);
      if (THEMES.some((entry) => entry.id === theme)) applyTheme(theme);
      // A native click toggles its own check mark, so put the right one back.
      syncThemeMenu();
      return;
    }
    if (!workspace || !connected || viewName === "connect" || settingsTab) return;
    if (id === "settings") return openSettings();
    if (id === "view.sidebar") return tablet ? toggleFold() : toggleRail();
    if (id === "view.search") return setPalette((was) => !was);
    if (id === "view.lumi") return tablet ? showLumi() : setLumi((was) => !was);
    const status = statusTarget(id);
    // The menu bar's Ask Lumi always opens, where the View menu's item toggles.
    if (status?.kind === "lumi") return showLumi();
    if (document.querySelector("dialog[open]")) return;
    if (id === "new.task" || status?.kind === "new_task") return setCreatingTask(true);
    if (status) {
      setPalette(false);
      if (status.kind === "agent") setAgentFocus({ id: status.id, tab: "tx" });
      if (status.kind === "issue") return setView({ name: "issue", id: status.id });
      return setView(status.kind === "view" ? ({ name: status.name } as View) : { name: "agents" });
    }
    if (id === "new.artifact") return setNewArtifact({});
    if (id === "new.project") {
      setView({ name: "projects" });
      return setPendingCreate("project");
    }
    if (id === "new.milestone") {
      setView({ name: "milestones" });
      return setPendingCreate("milestone");
    }
    const target = id.startsWith("go.") ? id.slice("go.".length) : null;
    if (target && GO_TARGETS.has(target)) {
      setPalette(false);
      setView({ name: target } as View);
    }
  };
  // Listeners subscribe once and always run the latest closure.
  const runCommandRef = useRef(runCommand);
  runCommandRef.current = runCommand;

  useEffect(() => {
    const onMenu = (event: Event) => {
      const id = (event as CustomEvent<unknown>).detail;
      if (typeof id === "string") runCommandRef.current(id);
    };
    window.addEventListener("hulahoop:menu", onMenu);
    return () => window.removeEventListener("hulahoop:menu", onMenu);
  }, []);

  // The Theme submenu is filled from theme.ts and follows every change, Settings' too.
  useEffect(() => {
    syncThemeMenu();
    window.addEventListener("hulahoop:theme", syncThemeMenu);
    return () => window.removeEventListener("hulahoop:theme", syncThemeMenu);
  }, []);

  /** Menu shortcuts belong to the native menu under the shell, and to this handler in a browser tab. */
  useEffect(() => {
    function onKey(event: KeyboardEvent) {
      const id = commandForKey(event);
      if (id) {
        if (hasShell()) return;
        event.preventDefault();
        runCommandRef.current(id);
        return;
      }
      // A bare `c` files a task too, unless the person is typing somewhere.
      const meta = event.metaKey || event.ctrlKey;
      if (!meta && !event.altKey && !event.shiftKey && event.key === "c" && !event.defaultPrevented && !isTyping(event.target)) {
        if (!document.querySelector("dialog[open]")) {
          event.preventDefault();
          setCreatingTask(true);
        }
      }
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [setCreatingTask]);
}

import { useCallback, useEffect, useState, type Dispatch, type SetStateAction } from "react";
import { connect, loadWorkspace, savedRemote, signOut, WORKSPACE_KEY, type Agent, type Project, type Workspace } from "./api";
import { watchWorkspace } from "./changes";
import type { NewTaskDraft } from "./components/NewTaskDialog";
import { isMobileShell } from "./shell";
import { CHECKING_TEXT, useServerCheck } from "./useServerCheck";
import type { View } from "./appView";

interface Args {
  setView: Dispatch<SetStateAction<View>>;
  setTaskDraft: Dispatch<SetStateAction<NewTaskDraft | null>>;
  setWsMenu: Dispatch<SetStateAction<boolean>>;
}

/** The session with the server and the workspace on screen: connecting, switching and signing out. */
export function useSession({ setView, setTaskDraft, setWsMenu }: Args): {
  error: string | null;
  setError: Dispatch<SetStateAction<string | null>>;
  workspace: Workspace | null;
  workspaces: Workspace[];
  projects: Project[];
  agents: Agent[];
  connected: boolean;
  setConnected: Dispatch<SetStateAction<boolean>>;
  checkStatus: string | null;
  load: (preferred?: string | null) => Promise<void>;
  reload: () => Promise<void>;
  switchWorkspace: (id: string) => Promise<void>;
  logOut: () => Promise<void>;
} {
  const [error, setError] = useState<string | null>(null);
  const [workspace, setWorkspace] = useState<Workspace | null>(null);
  const [workspaces, setWorkspaces] = useState<Workspace[]>([]);
  const [projects, setProjects] = useState<Project[]>([]);
  const [agents, setAgents] = useState<Agent[]>([]);
  const [connected, setConnected] = useState(false);

  const serverCheck = useServerCheck();
  const startCheck = serverCheck.start;
  const load = useCallback(async (preferred?: string | null) => {
    await connect();
    const waitForCheck = startCheck();
    const remembered = preferred ?? localStorage.getItem(WORKSPACE_KEY);
    const loaded = await loadWorkspace(remembered);
    await waitForCheck();
    setWorkspaces(loaded.workspaces);
    setWorkspace(loaded.workspace);
    localStorage.setItem(WORKSPACE_KEY, loaded.workspace.id);
    setProjects(loaded.projects);
    setAgents(loaded.agents);
    setError(null);
  }, [startCheck]);
  const checkStatus = serverCheck.checking ? CHECKING_TEXT : null;

  /** A different workspace means different projects, tasks and shelves. */
  const switchWorkspace = useCallback(
    async (id: string) => {
      localStorage.setItem(WORKSPACE_KEY, id);
      // The draft's project and milestone belong to the old workspace.
      setTaskDraft(null);
      await load(id);
      setWsMenu(false);
      setView({ name: "tasks" });
    },
    [load, setTaskDraft, setWsMenu, setView],
  );

  /** Forget a remote server's session, then show the connect screen. */
  const logOut = useCallback(async () => {
    setWsMenu(false);
    if (savedRemote()) await signOut();
    setConnected(false);
    setView({ name: "connect" });
  }, [setWsMenu, setView]);

  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        if (cancelled) return;
        // A phone has no server of its own to fall back to: without a saved one it signs in first.
        if (isMobileShell() && !savedRemote()) {
          setView({ name: "connect" });
          return;
        }
        await load();
        setConnected(true);
      } catch (cause) {
        setError(String(cause instanceof Error ? cause.message : cause));
        setView({ name: "connect" });
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [load, setView]);

  // One subscription for the workspace on screen; every screen listens to it.
  const workspaceId = workspace?.id ?? null;
  useEffect(() => watchWorkspace(workspaceId), [workspaceId]);

  const reload = useCallback(async () => {
    const loaded = await loadWorkspace();
    setWorkspace(loaded.workspace);
    setProjects(loaded.projects);
    setAgents(loaded.agents);
  }, []);

  return {
    error, setError, workspace, workspaces, projects, agents, connected, setConnected, checkStatus,
    load, reload, switchWorkspace, logOut,
  };
}

/* eslint-disable max-lines -- longer than the limit when it was set; split it */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  connect,
  loadArtifacts,
  loadDoneIssueCount,
  loadMilestones,
  loadOpenPullRequestCount,
  loadRecentRuns,
  loadSkills,
  loadWorkflow,
  loadWorkspace,
  loadWorkspaceIssues,
  savedRemote,
  signOut,
  type Agent,
  type Artifact,
  type IssueSummary,
  type Milestone,
  type Project,
  type RecentRun,
  type Workspace,
  type Skill,
  type WorkflowDoc,
} from "./api";
import { invoke, WORKSPACE_KEY } from "./api";
import { publishTaskLinks } from "./taskLinks";
import { taskLoad } from "./taskLoad";
import Artifacts from "./screens/Artifacts";
import Logo from "./components/Logo";
import NewArtifactDialog from "./components/NewArtifactDialog";
import { useToast } from "./components/Toast";
import Agents from "./screens/Agents";
import Icon from "./Icon";
import Connect from "./screens/Connect";
import Palette, { type PaletteTarget } from "./screens/Palette";
import Tasks from "./screens/Tasks";
import NewTaskDialog, { type NewTaskDraft } from "./components/NewTaskDialog";
import Milestones from "./screens/Milestones";
import Skills from "./screens/Skills";
import Routines from "./screens/Routines";
import WorkflowScreen from "./screens/Workflow";
import Lumi from "./screens/Lumi";
import PhoneSettings from "./screens/PhoneSettings";
import Settings from "./screens/Settings";
import CreateWorkspace from "./screens/CreateWorkspace";
import WorkspaceMenu from "./components/WorkspaceMenu";
import { Connectors } from "./screens/Connectors";
import Inbox from "./screens/Inbox";
import { Activity, Projects } from "./screens/Misc";
import PullRequests from "./screens/PullRequests";
import Cost from "./screens/Cost";
import { touches, useReloadOnChange, watchWorkspace } from "./changes";
import { ConnectionBanner } from "./components/ConnectionBanner";
import { UpdateBanner } from "./components/UpdateBanner";
import { clearOutdated } from "./serverAge";
import { CHECKING_TEXT, useServerCheck } from "./useServerCheck";
import { commandForKey, GO_VIEWS, hasShell, syncThemeMenu, type MenuCommand } from "./menu";
import { inboxItems } from "./inbox";
import { statusTarget } from "./statusMenu";
import { useStatusMenu } from "./useStatusMenu";
import { usePush } from "./usePush";
import { useSounds } from "./useSounds";
import { useDockBadge } from "./dockBadge";
import { useProposals } from "./useProposals";
import { useRoutines } from "./useRoutines";
import { navName } from "./railCount";
import RailBadge from "./components/RailBadge";
import { applyTheme, THEMES } from "./theme";
import { isMobileShell } from "./shell";
import { navOf, SCREEN_INFO, screenLabelOf, shows, stageShows, type ScreenName } from "./devices";
import { useDevice } from "./useDevice";
import TabBar from "./components/TabBar";
import TabletRail from "./components/TabletRail";
import { useRailFold } from "./railFold";
import { useLookedAt } from "./lumiContext";

/** The tables behind what the rail and the board draw: tasks, runs, shelves and counts. */
const SHELL_TABLES = [
  "issues",
  "issue_events",
  "issue_links",
  "comments",
  "runs",
  "reviews",
  "approvals",
  "artifacts",
  "artifact_files",
  "milestones",
  "workflows",
  "skills",
  "pull_requests",
];

type View =
  | { name: "inbox" }
  | { name: "tasks" }
  | { name: "projects" }
  | { name: "milestones" }
  | { name: "artifacts" }
  | { name: "agents" }
  | { name: "skills" }
  | { name: "routines"; selected?: string }
  | { name: "workflow" }
  | { name: "connectors" }
  | { name: "cost" }
  | { name: "prs" }
  | { name: "activity" }
  | { name: "issue"; id: string }
  | { name: "lumi" }
  | { name: "settings" }
  | { name: "connect" };

const RAIL_KEY = "hulahoop.rail";

/** Where the Go menu can take the person. */
const GO_TARGETS: ReadonlySet<string> = new Set([...GO_VIEWS, "skills", "routines", "workflow", "connectors"]);

/** The mark: a filled circle in the brand indigo, the same everywhere. */
/** True when a key press belongs to a field the person is typing in. */
function isTyping(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  return Boolean(target.closest("input, textarea, select, [contenteditable='true'], [contenteditable='']")) || target.isContentEditable;
}

export default function App() {
  const [error, setError] = useState<string | null>(null);
  const [workspace, setWorkspace] = useState<Workspace | null>(null);
  const [workspaces, setWorkspaces] = useState<Workspace[]>([]);
  const [projects, setProjects] = useState<Project[]>([]);
  const [agents, setAgents] = useState<Agent[]>([]);
  const [issues, setIssues] = useState<IssueSummary[]>([]);
  // The workspace whose tasks `issues` holds, so a switch never draws the old workspace's list.
  const [listFor, setListFor] = useState<string | null>(null);
  const [milestones, setMilestones] = useState<Milestone[]>([]);
  const [workflow, setWorkflow] = useState<WorkflowDoc | null>(null);
  const [skills, setSkills] = useState<Skill[]>([]);
  const [artifacts, setArtifacts] = useState<Artifact[]>([]);
  const [runners, setRunners] = useState<RecentRun[]>([]);
  const [view, setView] = useState<View>({ name: "tasks" });
  const [connected, setConnected] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  /** Project ids and "none" (tasks without a project); empty shows every task. */
  const [projectFilter, setProjectFilter] = useState<string[]>([]);
  /** Tasks shows only active work by default; done tasks stay on the server. */
  const [showDone, setShowDone] = useState(false);
  const [doneCount, setDoneCount] = useState(0);
  /** Open pull requests in the server's GitHub cache: the sidebar's count. */
  const [openPrs, setOpenPrs] = useState(0);
  const [creatingTask, setCreatingTask] = useState(false);
  /** What a dismissed New task sheet held, so reopening it brings the text back. */
  const [taskDraft, setTaskDraft] = useState<NewTaskDraft | null>(null);
  /** The open task as its detail loaded it: found even when the list left it out. */
  const [openDetail, setOpenDetail] = useState<{ id: string; key: string; title: string } | null>(null);
  /** Every task, done ones too, fetched when the palette opens so it can find them. */
  const [paletteIssues, setPaletteIssues] = useState<IssueSummary[] | null>(null);
  /** The palette's own load failed, so it searches only `issues`. */
  const [paletteFailed, setPaletteFailed] = useState(false);
  /** `issues` as last landed holds done tasks too, so the palette need not load them. */
  const [listHasDone, setListHasDone] = useState(false);
  const [collapsed, setCollapsed] = useState(localStorage.getItem(RAIL_KEY) === "collapsed");
  const toggleRail = useCallback(() => {
    setCollapsed((was) => {
      localStorage.setItem(RAIL_KEY, was ? "expanded" : "collapsed");
      return !was;
    });
  }, []);
  /** File → New Project… / New Milestone…: the screen opens its own dialog, once. */
  const [pendingCreate, setPendingCreate] = useState<"project" | "milestone" | null>(null);
  const clearPendingCreate = useCallback(() => setPendingCreate(null), []);

  /// On macOS the traffic lights sit inside the folded rail's 56px, so they go
  /// with the labels. Everywhere else this is a no-op.
  useEffect(() => {
    if (hasShell()) invoke("set_traffic_lights", { visible: !collapsed }).catch(() => undefined);
  }, [collapsed]);
  const [wsMenu, setWsMenu] = useState(false);
  const [palette, setPalette] = useState(false);
  const [newArtifact, setNewArtifact] = useState<{ issueId?: string; milestoneId?: string } | null>(null);
  const [artifactToast, showArtifactToast] = useToast();
  const [openArtifactId, setOpenArtifactId] = useState<string | null>(null);
  const [lumi, setLumi] = useState(false);
  /** A Lumi message to scroll to once the panel shows it. */
  const [lumiFocus, setLumiFocus] = useState<string | null>(null);
  /** An agent to show on the Agents screen, and on which tab: the menu bar asks
   *  for its transcript, the task panel for its diff. Agents clears it once shown. */
  const [agentFocus, setAgentFocus] = useState<{ id: string; tab: "diff" | "tx" } | null>(null);
  const [settingsTab, setSettingsTab] = useState<"personal" | "workspace" | null>(null);
  const [creatingWorkspace, setCreatingWorkspace] = useState(false);
  const settingsReturnFocus = useRef<HTMLElement | null>(null);
  const device = useDevice();
  const tablet = device === "tablet";
  const fold = useRailFold();
  const [lumiUnread, setLumiUnread] = useState(0);
  const workspaceSettings = shows(device, "workspace-settings");
  const openSettings = useCallback((tab: "personal" | "workspace" = "personal") => {
    settingsReturnFocus.current = document.activeElement as HTMLElement | null;
    setPalette(false);
    // A tablet's Settings is a screen with the personal settings only, whatever tab was asked for.
    if (tablet) return setView({ name: "settings" });
    setSettingsTab(workspaceSettings ? tab : "personal");
  }, [tablet, workspaceSettings]);
  /** Lumi on a tablet is a screen; elsewhere it is the panel over the page. */
  const showLumi = () => (tablet ? setView({ name: "lumi" }) : setLumi(true));

  useEffect(() => {
    document.documentElement.dataset.device = device;
  }, [device]);

  // A screen the device does not have falls back to Tasks.
  useEffect(() => {
    if (!stageShows(device, view.name)) setView({ name: "tasks" });
  }, [device, view.name]);
  // Settings opened at a phone width stays open as the tablet's screen, so the dialog never mounts there.
  useEffect(() => {
    if (!tablet || !settingsTab) return;
    setSettingsTab(null);
    setView({ name: "settings" });
  }, [tablet, settingsTab]);
  const openPersonalSettings = useCallback(() => openSettings("personal"), [openSettings]);
  const closeSettings = () => {
    setSettingsTab(null);
    requestAnimationFrame(() => {
      const target = settingsReturnFocus.current;
      if (target?.isConnected) target.focus();
      else document.querySelector<HTMLButtonElement>(".ws-btn")?.focus();
    });
  };

  // The page header's search field is the same door as ⌘K.
  useEffect(() => {
    const open = () => { if (!settingsTab) setPalette(true); };
    window.addEventListener("hulahoop:search", open);
    return () => window.removeEventListener("hulahoop:search", open);
  }, [settingsTab]);

  // Done tasks load only where something reads them: the All toggle on Tasks,
  // and the screens that report finished work.
  const onTaskScreen = view.name === "tasks" || view.name === "issue" || view.name === "inbox";
  const includeDone = showDone || !onTaskScreen;

  // Only the newest refresh may land, so a slow one started before the Active/All
  // toggle or the project filter changed cannot paint the old list back.
  const refreshTicket = useRef(0);
  // Bumped when the Skills screen hands its list back: a refresh started before
  // that would otherwise put older skills into App's copy.
  const skillsEpoch = useRef(0);

  const refresh = useCallback(async () => {
    if (!workspace) return;
    const ticket = ++refreshTicket.current;
    const epoch = skillsEpoch.current;
    try {
      const [nextIssues, nextDone, nextMilestones, nextArtifacts, nextWorkflow, nextSkills, nextRuns, nextPrs] =
        await Promise.all([
          loadWorkspaceIssues(workspace.id, includeDone),
          loadDoneIssueCount(workspace.id, projectFilter),
          loadMilestones(workspace.id),
          loadArtifacts(workspace.id),
          loadWorkflow(workspace.id),
          loadSkills(workspace.id),
          loadRecentRuns(workspace.id, 150),
          // Reads the server's cache, never GitHub; a count it cannot give keeps the last one.
          loadOpenPullRequestCount().catch(() => null),
        ]);
      if (ticket !== refreshTicket.current) return;
      setIssues(nextIssues);
      setListFor(workspace.id);
      setListHasDone(includeDone);
      setDoneCount(nextDone);
      setMilestones(nextMilestones);
      setArtifacts(nextArtifacts);
      setWorkflow(nextWorkflow);
      if (epoch === skillsEpoch.current) setSkills(nextSkills);
      setRunners(nextRuns);
      if (nextPrs !== null) setOpenPrs(nextPrs);
      setError(null);
    } catch (cause) {
      if (ticket === refreshTicket.current) setError(String(cause instanceof Error ? cause.message : cause));
    }
  }, [workspace, includeDone, projectFilter]);
  // Stable, so the pull request screen does not reload its list every time the app re-renders.
  const refreshQuietly = useCallback(() => void refresh(), [refresh]);
  // A screen's write can land after a workspace switch; its copy then belongs
  // to a workspace no longer on screen and must not become App's.
  const shownWorkspace = useRef<string | null>(null);
  shownWorkspace.current = workspace?.id ?? null;
  const keepSkills = useCallback((from: string, list: Skill[]) => {
    if (from !== shownWorkspace.current) return;
    skillsEpoch.current += 1;
    setSkills(list);
  }, []);
  const keepWorkflow = useCallback(
    (from: string, saved: WorkflowDoc) => {
      if (from !== shownWorkspace.current) return;
      setWorkflow(saved);
      void refresh();
    },
    [refresh],
  );
  // The open artifact is a one-shot: leaving the page must not reopen it on return.
  useEffect(() => {
    if (view.name !== "artifacts") setOpenArtifactId(null);
  }, [view.name]);
  const openConnectors = useCallback(() => setView({ name: "connectors" }), []);
  const clearAgentFocus = useCallback(() => setAgentFocus(null), []);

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
    [load],
  );

  /** Forget a remote server's session, then show the connect screen. */
  const logOut = useCallback(async () => {
    setWsMenu(false);
    if (savedRemote()) await signOut();
    setConnected(false);
    setView({ name: "connect" });
  }, []);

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
  }, [load]);

  // One subscription for the workspace on screen; every screen listens to it.
  const workspaceId = workspace?.id ?? null;
  useEffect(() => watchWorkspace(workspaceId), [workspaceId]);

  // The rail and the board load once, then again when the server says something
  // they show has changed. A change that lands during a reload runs one more.
  useEffect(() => {
    void refresh();
  }, [refresh]);
  useReloadOnChange(refresh, (change) => touches(change, SHELL_TABLES));
  useStatusMenu({
    workspaceId: connected && view.name !== "connect" ? workspaceId : null,
    issues,
    runs: runners,
    agents,
    milestones,
  });
  const listedWorkspace = connected && view.name !== "connect" && listFor === workspaceId ? workspaceId : null;
  useSounds({ workspaceId: listedWorkspace, issues, onInbox: view.name === "inbox" });
  const push = usePush({
    workspaceId: listedWorkspace,
    issues,
    onOpen: (target) => {
      setLumi(false);
      setSettingsTab(null);
      setView(target.view === "issue" ? { name: "issue", id: target.id } : { name: "inbox" });
    },
  });
  const { proposals, reload: reloadProposals } = useProposals(connected && view.name !== "connect" ? workspaceId : null);
  const { routines, reload: reloadRoutines } = useRoutines(connected && view.name !== "connect" ? workspaceId : null);
  useDockBadge(connected && view.name !== "connect" && workspaceId ? inboxItems(issues).length : 0);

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
    if (!workspace || !connected || view.name === "connect" || settingsTab) return;
    if (id === "settings") return openSettings();
    if (id === "view.sidebar") return tablet ? fold.toggle() : toggleRail();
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
  }, []);

  const reload = useCallback(async () => {
    const loaded = await loadWorkspace();
    setWorkspace(loaded.workspace);
    setProjects(loaded.projects);
    setAgents(loaded.agents);
  }, []);

  useEffect(() => {
    if (!palette || !workspace || (listFor === workspace.id && listHasDone)) {
      setPaletteIssues(null);
      setPaletteFailed(false);
      return;
    }
    let live = true;
    setPaletteFailed(false);
    loadWorkspaceIssues(workspace.id, true)
      .then((all) => live && setPaletteIssues(all))
      .catch(() => {
        if (live) setPaletteFailed(true);
      });
    return () => {
      live = false;
    };
  }, [palette, workspace, listFor, listHasDone]);

  const openIssue =
    view.name !== "issue"
      ? null
      : openDetail?.id === view.id
        ? openDetail
        : (issues.find((issue) => issue.id === view.id) ?? null);
  /** What Lumi is told the person is looking at. */
  const lumiContext = useLookedAt(
    view.name === "issue" && openIssue
      ? `Task ${openIssue.key} — ${openIssue.title}`
      : view.name === "tasks"
        ? "the board"
        : view.name,
    view.name === "lumi",
  );
  const filterProjectId = projectFilter.find((id) => id !== "none") ?? null;
  const project = useMemo(
    () => projects.find((entry) => entry.id === filterProjectId) ?? projects[0] ?? null,
    [projects, filterProjectId],
  );
  // A task key written in markdown links only to a task this workspace has loaded.
  const taskKeys = useMemo(() => issues.map((issue) => issue.key), [issues]);
  const openTaskByKey = useCallback(
    (key: string) => {
      const issue = issues.find((entry) => entry.key === key);
      if (issue) setView({ name: "issue", id: issue.id });
    },
    [issues],
  );
  useEffect(() => {
    publishTaskLinks({ keys: taskKeys, open: openTaskByKey });
    return () => publishTaskLinks(null);
  }, [taskKeys, openTaskByKey]);

  if (view.name === "connect" || !connected) {
    return (
      <Connect
        failure={error}
        status={checkStatus}
        onCancel={connected ? () => setView({ name: "tasks" }) : undefined}
        onConnected={() => {
          clearOutdated();
          setConnected(false);
          setView({ name: "tasks" });
          void load()
            .then(() => setConnected(true))
            .catch((cause) => {
              setError(String(cause instanceof Error ? cause.message : cause));
              setView({ name: "connect" });
            });
        }}
      />
    );
  }

  if (error && !workspace) {
    return (
      <main className="boot">
        <h1>Hulahoop</h1>
        <p className="error">{error}</p>
        <button onClick={() => setView({ name: "connect" })}>connect to another server</button>
      </main>
    );
  }

  if (!workspace) {
    return (
      <main className="boot">
        <h1>Hulahoop</h1>
        <p className="hint">loading the workspace…</p>
        {checkStatus && <p className="hint">{checkStatus}</p>}
      </main>
    );
  }

  const inboxCount = inboxItems(issues).length;
  const openTasks = issues.filter((issue) => !["done", "cancelled"].includes(issue.status)).length;
  const running = runners.filter((run) => run.status === "running").length;

  const counts: Partial<Record<ScreenName, number>> = {
    inbox: inboxCount,
    tasks: openTasks,
    milestones: milestones.filter((m) => m.status === "open").length,
    artifacts: artifacts.length,
    agents: running,
    routines: routines.filter((routine) => routine.active).length,
    prs: openPrs,
  };
  const hot: readonly ScreenName[] = ["inbox", "prs"];
  const items = navOf("desktop").map((name) => ({ name, ...SCREEN_INFO[name], count: counts[name], hot: hot.includes(name) }));
  const phone = device === "phone";
  const tabs = navOf("phone").map((name) => ({ name, ...SCREEN_INFO[name], count: hot.includes(name) ? counts[name] : undefined }));

  const initial = workspaces.find((entry) => entry.id === workspace.id)?.name?.[0] ?? "H";

  /** The workspace button and its menu, at the end of either sidebar. */
  const workspaceFooter = (folded: boolean) => (
    <footer className="ws-foot">
      <button
        className="ws-btn"
        onClick={() => setWsMenu(!wsMenu)}
        aria-haspopup="menu"
        aria-expanded={wsMenu}
        title={folded ? workspace.name : "Switch workspace"}
      >
        <span className="ws-av">{initial}</span>
        {!folded ? (
          <>
            <span className="ws-name">{workspace.name}</span>
            <Icon name="updown" size={13} />
          </>
        ) : null}
      </button>

      {wsMenu ? (
        <WorkspaceMenu
          workspaces={workspaces}
          currentId={workspace.id}
          onSwitch={(id) => void switchWorkspace(id)}
          onSettings={() => {
            setWsMenu(false);
            openSettings();
          }}
          onCreate={() => {
            setWsMenu(false);
            setPalette(false);
            setCreatingWorkspace(true);
          }}
          onLogOut={() => void logOut()}
        />
      ) : null}
    </footer>
  );

  const shellClass = phone ? "shell phone" : tablet ? (fold.open ? "shell tablet" : "shell tablet rail-folded") : collapsed ? "shell collapsed" : "shell";
  const lumiPanel = (
    <Lumi
      workspace={workspace}
      context={lumiContext}
      open={tablet ? view.name === "lumi" : lumi}
      screen={tablet}
      onToggle={setLumi}
      onUnread={setLumiUnread}
      onActed={() => void refresh()}
      onOpenSettings={tablet ? undefined : () => openSettings("workspace")}
      onOpenIssue={(id) => {
        if (phone) setLumi(false);
        setView({ name: "issue", id });
      }}
      onOpenArtifact={(id) => {
        setOpenArtifactId(id);
        setView({ name: "artifacts" });
      }}
      onOpenRoutine={(id) => setView({ name: "routines", selected: id })}
      focusMessage={lumiFocus}
      onFocused={() => setLumiFocus(null)}
      back={phone ? screenLabelOf(view.name) : undefined}
    />
  );

  return (
    <div className={shellClass}>
      <ConnectionBanner onSignIn={() => void logOut()} />
      <UpdateBanner />
      {tablet ? (
        <TabletRail
          open={fold.open}
          onToggle={fold.toggle}
          current={view.name === "issue" ? "tasks" : view.name}
          counts={{ inbox: inboxCount, prs: openPrs, lumi: lumiUnread }}
          onPick={(name) => (name === "settings" ? openSettings() : setView({ name } as View))}
          footer={workspaceFooter(!fold.open)}
        />
      ) : null}
      {phone || tablet ? null : <aside className={collapsed ? "rail collapsed" : "rail"}>
        <div className="brand" data-drag>
          {collapsed ? null : <Logo />}
          {collapsed ? null : <span className="name">Hulahoop</span>}
          <button
            className="ghost small rail-toggle"
            onClick={toggleRail}
            title={collapsed ? "Show the sidebar (⌥⌘S)" : "Hide the sidebar (⌥⌘S)"}
            aria-label={collapsed ? "Show the sidebar" : "Hide the sidebar"}
          >
            <Icon name="sidebar" size={15} />
          </button>
        </div>

        <nav>
          {items.map((item) => {
            // An open task is still the Tasks screen, with a panel over it.
            const current = view.name === item.name || (item.name === "tasks" && view.name === "issue");
            return (
              <button
                key={item.name}
                className={current ? "on" : ""}
                aria-current={current ? "page" : undefined}
                onClick={() => setView({ name: item.name } as View)}
                title={collapsed ? item.label : undefined}
                aria-label={navName(item.label, item.count)}
              >
                <Icon name={item.icon} />
                {collapsed && item.hot ? <RailBadge count={item.count ?? 0} /> : null}
                {!collapsed ? <span className="label">{item.label}</span> : null}
                {!collapsed && item.count ? (
                  <span className={item.hot && item.count > 0 ? "tally hot" : "tally"}>{item.count}</span>
                ) : null}
              </button>
            );
          })}
        </nav>

        {workspaceFooter(collapsed)}
      </aside>}

      {palette ? (
        <Palette
          issues={paletteIssues ?? issues}
          loadFailed={paletteFailed}
          agents={agents}
          onClose={() => setPalette(false)}
          onPick={(target: PaletteTarget) => {
            setPalette(false);
            if (target.kind === "view") {
              if (target.id === "new-artifact") setNewArtifact({});
              else if (target.id === "settings") openSettings();
              else setView({ name: target.id } as View);
            }
            if (target.kind === "issue") setView({ name: "issue", id: target.id });
            if (target.kind === "agent") setView({ name: "agents" });
          }}
        />
      ) : null}

      <main className="stage">
        {notice && (
          <div className="notice" onClick={() => setNotice(null)} role="status">
            {notice}
          </div>
        )}

        {view.name === "inbox" && (
          <Inbox
            issues={issues}
            proposals={proposals}
            onProposalsChanged={reloadProposals}
            projects={projects}
            workflow={workflow}
            onOpenTask={(id) => setView({ name: "issue", id })}
            onOpenSettings={openPersonalSettings}
            onChanged={refreshQuietly}
            openId={push.openId}
            onOpened={push.opened}
          />
        )}

        {view.name === "projects" && (
          <Projects
            projects={projects}
            issues={issues}
            milestones={milestones}
            workspace={workspace}
            onChanged={reload}
            createRequested={pendingCreate === "project"}
            onCreateHandled={clearPendingCreate}
            onOpenTasks={(filter) => {
              setProjectFilter([filter]);
              setView({ name: "tasks" });
            }}
          />
        )}

        {view.name === "connectors" && <Connectors onOpenSettings={openPersonalSettings} />}

        {view.name === "cost" && <Cost workspaceId={workspace.id} agents={agents} onOpen={(id) => setView({ name: "issue", id })} />}

        {view.name === "prs" && (
          <PullRequests
            onOpenTask={(id) => setView({ name: "issue", id })}
            onOpenSettings={phone ? undefined : openPersonalSettings}
            onOpenConnectors={phone ? undefined : openConnectors}
            onChanged={refreshQuietly}
          />
        )}

        {view.name === "activity" && (
          <Activity
            runners={runners}
            issues={issues}
            agents={agents}
            onOpen={(id) => setView({ name: "issue", id })}
          />
        )}

        {view.name === "skills" && (
          <Skills
            key={workspace.id}
            workspaceId={workspace.id}
            appSkills={listFor === workspace.id ? skills : null}
            onList={(list) => keepSkills(workspace.id, list)}
          />
        )}

        {view.name === "routines" && (
          <Routines
            // A new key starts the screen again, so a second Open routine lands too.
            key={view.selected ?? "list"}
            initialSelectedId={view.selected ?? null}
            routines={routines}
            onChanged={reloadRoutines}
            onOpenReport={(messageId) => {
              setLumiFocus(messageId);
              showLumi();
            }}
          />
        )}

        {view.name === "agents" && (
          <Agents
            workspaceId={workspace.id}
            agents={agents}
            skills={skills}
            issues={issues}
            runs={runners}
            repoId={projects.flatMap((entry) => entry.repos)[0]?.id ?? null}
            projectId={project?.id ?? null}
            onChanged={reload}
            onOpenSkills={() => setView({ name: "skills" })}
            onOpenIssue={(id) => setView({ name: "issue", id })}
            onOpenConnectors={() => setView({ name: "connectors" })}
            focusAgentId={agentFocus?.id ?? null}
            focusTab={agentFocus?.tab}
            onFocusHandled={clearAgentFocus}
          />
        )}

        {view.name === "workflow" && (
          <WorkflowScreen
            key={workspace.id}
            workspaceId={workspace.id}
            agents={agents}
            appWorkflow={listFor === workspace.id ? workflow : null}
            onSaved={(saved) => keepWorkflow(workspace.id, saved)}
          />
        )}

        {(view.name === "tasks" || view.name === "issue") && (
          <Tasks
            workspaceId={workspace.id}
            issues={issues}
            projects={projects}
            agents={agents}
            milestones={milestones}
            columns={workflow?.sections.map((section) => ({
              status: section.status,
              title: section.title,
              owner: section.owner,
            }))}
            projectFilter={projectFilter}
            onProjectFilter={setProjectFilter}
            showDone={showDone}
            onShowDone={setShowDone}
            doneCount={doneCount}
            openId={view.name === "issue" ? view.id : null}
            onOpen={(id) => setView(id ? { name: "issue", id } : { name: "tasks" })}
            onNew={() => setCreatingTask(true)}
            artifacts={artifacts}
            onOpenArtifact={(id) => {
              setOpenArtifactId(id);
              setView({ name: "artifacts" });
            }}
            onOpenAgent={(id) => {
              setAgentFocus({ id, tab: "diff" });
              setView({ name: "agents" });
            }}
            onOpenRelease={() => setView({ name: "milestones" })}
            onChanged={refresh}
            onDetail={setOpenDetail}
            load={taskLoad(listFor, workspace.id, error)}
            onRetry={refresh}
          />
        )}

        {view.name === "milestones" && (
          <Milestones
            workspaceId={workspace.id}
            projects={projects}
            milestones={milestones}
            issues={issues}
            artifacts={artifacts}
            columns={workflow?.sections.map((section) => ({
              status: section.status,
              title: section.title,
              owner: section.owner,
            }))}
            onChanged={refresh}
            onOpenIssue={(id) => setView({ name: "issue", id })}
            onOpenArtifacts={() => setView({ name: "artifacts" })}
            onNewArtifact={(milestoneId) => setNewArtifact({ milestoneId })}
            createRequested={pendingCreate === "milestone"}
            onCreateHandled={clearPendingCreate}
          />
        )}

        {view.name === "artifacts" && (
          <Artifacts
            workspaceId={workspace.id}
            projects={projects}
            milestones={milestones}
            issues={issues}
            artifacts={artifacts}
            initialOpenId={openArtifactId}
            onChanged={refresh}
            onOpenIssue={(id) => setView({ name: "issue", id })}
            onOpenMilestones={() => setView({ name: "milestones" })}
          />
        )}

        {tablet && view.name === "settings" && (
          <PhoneSettings
            key={workspace.id}
            tablet
            workspace={workspace}
            onChanged={reload}
            onSignOut={() => void logOut()}
          />
        )}

        {tablet ? lumiPanel : null}
      </main>

      {phone && !lumi ? (
        <TabBar
          tabs={tabs}
          current={settingsTab ? "settings" : view.name === "issue" ? "tasks" : view.name}
          onPick={(name) => {
            if (name === "settings") return openSettings();
            if (settingsTab) closeSettings();
            setView({ name } as View);
          }}
        />
      ) : null}

      {settingsTab && (phone ? (
        <PhoneSettings
          key={workspace.id}
          workspace={workspace}
          onChanged={reload}
          onSignOut={() => { closeSettings(); void logOut(); }}
        />
      ) : (
        <Settings
          key={`${workspace.id}-${settingsTab}`}
          workspace={workspace}
          initialTab={settingsTab}
          workspaceTab={workspaceSettings}
          onChanged={reload}
          onClose={closeSettings}
        />
      ))}

      {creatingTask && (
        <NewTaskDialog
          workspaceId={workspace.id}
          projects={projects}
          agents={agents}
          milestones={milestones}
          defaultProjectId={filterProjectId}
          draft={taskDraft}
          onDraft={setTaskDraft}
          onCreated={async (issue) => {
            await refresh();
            setView({ name: "issue", id: issue.id });
          }}
          onClose={() => setCreatingTask(false)}
        />
      )}

      {newArtifact && (
        <NewArtifactDialog
          workspaceId={workspace.id}
          projects={projects}
          milestones={milestones}
          issues={issues}
          preset={newArtifact}
          onToast={(text, bad) => showArtifactToast(text, bad)}
          onCreated={async (artifact) => {
            await refresh();
            setOpenArtifactId(artifact.id);
            setView({ name: "artifacts" });
          }}
          onClose={() => setNewArtifact(null)}
        />
      )}

      {artifactToast}

      {creatingWorkspace && (
        <CreateWorkspace
          onCreated={switchWorkspace}
          onClose={() => setCreatingWorkspace(false)}
        />
      )}

      {tablet ? null : lumiPanel}
    </div>
  );
}

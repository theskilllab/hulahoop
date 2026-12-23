import { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "./api";
import type { View } from "./appView";
import { publishTaskLinks } from "./taskLinks";
import NewArtifactDialog from "./components/NewArtifactDialog";
import { useToast } from "./components/Toast";
import Connect from "./screens/Connect";
import Palette, { type PaletteTarget } from "./screens/Palette";
import NewTaskDialog, { type NewTaskDraft } from "./components/NewTaskDialog";
import Lumi from "./screens/Lumi";
import PhoneSettings from "./screens/PhoneSettings";
import Settings from "./screens/Settings";
import CreateWorkspace from "./screens/CreateWorkspace";
import Rail from "./components/Rail";
import Stage from "./components/Stage";
import WorkspaceFooter from "./components/WorkspaceFooter";
import { ConnectionBanner } from "./components/ConnectionBanner";
import { UpdateBanner } from "./components/UpdateBanner";
import { clearOutdated } from "./serverAge";
import { hasShell } from "./menu";
import { inboxItems } from "./inbox";
import { useStatusMenu } from "./useStatusMenu";
import { usePush } from "./usePush";
import { useSounds } from "./useSounds";
import { useDockBadge } from "./dockBadge";
import { useProposals } from "./useProposals";
import { useRoutines } from "./useRoutines";
import { navOf, SCREEN_INFO, screenLabelOf, shows, stageShows, type ScreenName } from "./devices";
import { useDevice } from "./useDevice";
import TabBar from "./components/TabBar";
import TabletRail from "./components/TabletRail";
import { useRailFold } from "./railFold";
import { useLookedAt } from "./lumiContext";
import { useCommands } from "./useCommands";
import { useSession } from "./useSession";
import { useSettingsDoor } from "./useSettingsDoor";
import { usePaletteIssues, useWorkspaceData } from "./useWorkspaceData";

const RAIL_KEY = "hulahoop.rail";

export default function App() {
  const [view, setView] = useState<View>({ name: "tasks" });
  const [notice, setNotice] = useState<string | null>(null);
  /** Project ids and "none" (tasks without a project); empty shows every task. */
  const [projectFilter, setProjectFilter] = useState<string[]>([]);
  /** Tasks shows only active work by default; done tasks stay on the server. */
  const [showDone, setShowDone] = useState(false);
  const [creatingTask, setCreatingTask] = useState(false);
  /** What a dismissed New task sheet held, so reopening it brings the text back. */
  const [taskDraft, setTaskDraft] = useState<NewTaskDraft | null>(null);
  /** The open task as its detail loaded it: found even when the list left it out. */
  const [openDetail, setOpenDetail] = useState<{ id: string; key: string; title: string } | null>(null);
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
  const [creatingWorkspace, setCreatingWorkspace] = useState(false);
  const device = useDevice();
  const tablet = device === "tablet";
  const fold = useRailFold();
  const [lumiUnread, setLumiUnread] = useState(0);
  const workspaceSettings = shows(device, "workspace-settings");
  /** Lumi on a tablet is a screen; elsewhere it is the panel over the page. */
  const showLumi = () => (tablet ? setView({ name: "lumi" }) : setLumi(true));

  useEffect(() => {
    document.documentElement.dataset.device = device;
  }, [device]);

  // A screen the device does not have falls back to Tasks.
  useEffect(() => {
    if (!stageShows(device, view.name)) setView({ name: "tasks" });
  }, [device, view.name]);
  const { settingsTab, setSettingsTab, openSettings, openPersonalSettings, closeSettings } = useSettingsDoor({
    tablet,
    workspaceSettings,
    setPalette,
    setView,
  });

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

  // The open artifact is a one-shot: leaving the page must not reopen it on return.
  useEffect(() => {
    if (view.name !== "artifacts") setOpenArtifactId(null);
  }, [view.name]);
  const openConnectors = useCallback(() => setView({ name: "connectors" }), []);
  const clearAgentFocus = useCallback(() => setAgentFocus(null), []);

  const {
    error, setError, workspace, workspaces, projects, agents, connected, setConnected, checkStatus,
    load, reload, switchWorkspace, logOut,
  } = useSession({ setView, setTaskDraft, setWsMenu });
  const workspaceId = workspace?.id ?? null;

  const data = useWorkspaceData({ workspace, includeDone, projectFilter, setError });
  const { issues, listFor, listHasDone, milestones, artifacts, runners, openPrs, refresh } = data;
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

  useCommands({
    workspace,
    connected,
    viewName: view.name,
    settingsTab,
    tablet,
    toggleFold: fold.toggle,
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
  });

  const { paletteIssues, paletteFailed } = usePaletteIssues({ palette, workspace, listFor, listHasDone });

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

  /** The workspace button and its menu, at the end of either sidebar. */
  const footer = (folded: boolean) => (
    <WorkspaceFooter
      workspace={workspace}
      workspaces={workspaces}
      folded={folded}
      menuOpen={wsMenu}
      setMenuOpen={setWsMenu}
      onSwitch={(id) => void switchWorkspace(id)}
      onOpenSettings={openSettings}
      onCreate={() => {
        setPalette(false);
        setCreatingWorkspace(true);
      }}
      onLogOut={() => void logOut()}
    />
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
          footer={footer(!fold.open)}
        />
      ) : null}
      {phone || tablet ? null : (
        <Rail
          collapsed={collapsed}
          onToggle={toggleRail}
          items={items}
          viewName={view.name}
          onPick={(name) => setView({ name } as View)}
          footer={footer(collapsed)}
        />
      )}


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

      <Stage
        view={view}
        setView={setView}
        workspace={workspace}
        projects={projects}
        agents={agents}
        error={error}
        reload={reload}
        logOut={logOut}
        data={data}
        proposals={proposals}
        reloadProposals={reloadProposals}
        routines={routines}
        reloadRoutines={reloadRoutines}
        push={push}
        phone={phone}
        tablet={tablet}
        project={project}
        notice={notice}
        setNotice={setNotice}
        projectFilter={projectFilter}
        setProjectFilter={setProjectFilter}
        showDone={showDone}
        setShowDone={setShowDone}
        pendingCreate={pendingCreate}
        clearPendingCreate={clearPendingCreate}
        openArtifactId={openArtifactId}
        setOpenArtifactId={setOpenArtifactId}
        agentFocus={agentFocus}
        setAgentFocus={setAgentFocus}
        clearAgentFocus={clearAgentFocus}
        setCreatingTask={setCreatingTask}
        setNewArtifact={setNewArtifact}
        setOpenDetail={setOpenDetail}
        setLumiFocus={setLumiFocus}
        showLumi={showLumi}
        openPersonalSettings={openPersonalSettings}
        openConnectors={openConnectors}
      >
        {tablet ? lumiPanel : null}
      </Stage>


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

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
  useLocalServer,
  type Agent,
  type Artifact,
  type Connection,
  type IssueSummary,
  type Milestone,
  type Project,
  type RecentRun,
  type Workspace,
  type Skill,
  type WorkflowDoc,
} from "./api";
import { invoke, WORKSPACE_KEY } from "./api";
import { applyTheme, resolvedTheme, savedPalette, themeOf, THEMES } from "./theme";
import Artifacts from "./screens/Artifacts";
import NewArtifactDialog from "./components/NewArtifactDialog";
import { useToast } from "./components/Toast";
import Agents from "./screens/Agents";
import Icon from "./Icon";
import Connect from "./screens/Connect";
import Palette, { type PaletteTarget } from "./screens/Palette";
import Tasks from "./screens/Tasks";
import NewTaskDialog, { type NewTaskDraft } from "./components/NewTaskDialog";
import Milestones from "./screens/Milestones";
import Memories from "./screens/Memories";
import Skills from "./screens/Skills";
import WorkflowScreen from "./screens/Workflow";
import Lumi from "./screens/Lumi";
import Settings from "./screens/Settings";
import CreateWorkspace from "./screens/CreateWorkspace";
import { Connectors } from "./screens/Connectors";
import { Activity, Inbox, Projects } from "./screens/Misc";
import PullRequests from "./screens/PullRequests";
import Cost from "./screens/Cost";
import { touches, useReloadOnChange, watchWorkspace } from "./changes";

/** The tables behind what the rail and the board draw: tasks, runs, shelves and counts. */
const SHELL_TABLES = [
  "issues",
  "issue_events",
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
  | { name: "memory" }
  | { name: "workflow" }
  | { name: "connectors" }
  | { name: "cost" }
  | { name: "prs" }
  | { name: "activity" }
  | { name: "issue"; id: string }
  | { name: "connect" };

const RAIL_KEY = "hulahoop.rail";

/** The mark: a filled circle in the brand indigo, the same everywhere. */
/** True when a key press belongs to a field the person is typing in. */
function isTyping(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  return Boolean(target.closest("input, textarea, select, [contenteditable='true'], [contenteditable='']")) || target.isContentEditable;
}

function Logo() {
  return (
    <svg width="16" height="16" viewBox="0 0 16 16" aria-hidden="true">
      <circle cx="8" cy="8" r="7" fill="var(--brand)" />
    </svg>
  );
}

export default function App() {
  const [connection, setConnection] = useState<Connection | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [workspace, setWorkspace] = useState<Workspace | null>(null);
  const [workspaces, setWorkspaces] = useState<Workspace[]>([]);
  const [projects, setProjects] = useState<Project[]>([]);
  const [agents, setAgents] = useState<Agent[]>([]);
  const [issues, setIssues] = useState<IssueSummary[]>([]);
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
  const [collapsed, setCollapsed] = useState(localStorage.getItem(RAIL_KEY) === "collapsed");

  /// On macOS the traffic lights sit inside the folded rail's 56px, so they go
  /// with the labels. Everywhere else this is a no-op.
  useEffect(() => {
    invoke("set_traffic_lights", { visible: !collapsed }).catch(() => undefined);
  }, [collapsed]);
  const [wsMenu, setWsMenu] = useState(false);
  const [palette, setPalette] = useState(false);
  const [newArtifact, setNewArtifact] = useState<{ issueId?: string; milestoneId?: string } | null>(null);
  const [artifactToast, showArtifactToast] = useToast();
  const [openArtifactId, setOpenArtifactId] = useState<string | null>(null);
  const [lumi, setLumi] = useState(false);
  const [settingsTab, setSettingsTab] = useState<"personal" | "workspace" | null>(null);
  const [creatingWorkspace, setCreatingWorkspace] = useState(false);
  const settingsReturnFocus = useRef<HTMLElement | null>(null);
  const openSettings = useCallback((tab: "personal" | "workspace" = "personal") => {
    settingsReturnFocus.current = document.activeElement as HTMLElement | null;
    setPalette(false);
    setSettingsTab(tab);
  }, []);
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

  const refresh = useCallback(async () => {
    if (!workspace) return;
    const ticket = ++refreshTicket.current;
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
      setDoneCount(nextDone);
      setMilestones(nextMilestones);
      setArtifacts(nextArtifacts);
      setWorkflow(nextWorkflow);
      setSkills(nextSkills);
      setRunners(nextRuns);
      if (nextPrs !== null) setOpenPrs(nextPrs);
      setError(null);
    } catch (cause) {
      if (ticket === refreshTicket.current) setError(String(cause instanceof Error ? cause.message : cause));
    }
  }, [workspace, includeDone, projectFilter]);
  // Stable, so the pull request screen does not reload its list every time the app re-renders.
  const refreshQuietly = useCallback(() => void refresh(), [refresh]);
  // The open artifact is a one-shot: leaving the page must not reopen it on return.
  useEffect(() => {
    if (view.name !== "artifacts") setOpenArtifactId(null);
  }, [view.name]);
  const openConnectors = useCallback(() => setView({ name: "connectors" }), []);

  const load = useCallback(async (preferred?: string | null) => {
    const info = await connect();
    setConnection(info);
    const remembered = preferred ?? localStorage.getItem(WORKSPACE_KEY);
    const loaded = await loadWorkspace(remembered);
    setWorkspaces(loaded.workspaces);
    setWorkspace(loaded.workspace);
    localStorage.setItem(WORKSPACE_KEY, loaded.workspace.id);
    setProjects(loaded.projects);
    setAgents(loaded.agents);
    setError(null);
  }, []);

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

  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        if (cancelled) return;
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

  /** ⌘, opens settings, ⌥⌘S folds the rail — the two the prototype promises. */
  useEffect(() => {
    function onKey(event: KeyboardEvent) {
      const meta = event.metaKey || event.ctrlKey;
      if (settingsTab) {
        if (meta && [",", "k", "n", "j", "s"].includes(event.key.toLowerCase())) event.preventDefault();
        return;
      }
      if (meta && event.key === ",") {
        event.preventDefault();
        openSettings();
      }
      if (meta && event.altKey && event.key.toLowerCase() === "s") {
        event.preventDefault();
        setCollapsed((was) => {
          localStorage.setItem(RAIL_KEY, was ? "expanded" : "collapsed");
          return !was;
        });
      }
      if (meta && event.key.toLowerCase() === "k") {
        event.preventDefault();
        setPalette((was) => !was);
      }
      if (meta && event.key.toLowerCase() === "n") {
        event.preventDefault();
        setCreatingTask(true);
      }
      // A bare `c` files a task too, unless the person is typing somewhere.
      if (!meta && !event.altKey && !event.shiftKey && event.key === "c" && !event.defaultPrevented && !isTyping(event.target)) {
        if (!document.querySelector("dialog[open]")) {
          event.preventDefault();
          setCreatingTask(true);
        }
      }
      if (meta && event.key.toLowerCase() === "j") {
        event.preventDefault();
        setLumi((was) => !was);
      }
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [openSettings, settingsTab]);

  const reload = useCallback(async () => {
    const loaded = await loadWorkspace();
    setWorkspace(loaded.workspace);
    setProjects(loaded.projects);
    setAgents(loaded.agents);
  }, []);

  useEffect(() => {
    if (!palette || !workspace) {
      setPaletteIssues(null);
      return;
    }
    let live = true;
    loadWorkspaceIssues(workspace.id, true)
      .then((all) => live && setPaletteIssues(all))
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [palette, workspace]);

  const openIssue =
    view.name !== "issue"
      ? null
      : openDetail?.id === view.id
        ? openDetail
        : (issues.find((issue) => issue.id === view.id) ?? null);
  const filterProjectId = projectFilter.find((id) => id !== "none") ?? null;
  const project = useMemo(
    () => projects.find((entry) => entry.id === filterProjectId) ?? projects[0] ?? null,
    [projects, filterProjectId],
  );

  if (view.name === "connect" || !connected) {
    return (
      <Connect
        failure={error}
        onCancel={connected ? () => setView({ name: "tasks" }) : undefined}
        onConnected={() => {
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
      </main>
    );
  }

  const inboxCount = issues.filter((issue) => ["blocked", "in_review"].includes(issue.status)).length;
  const openTasks = issues.filter((issue) => !["done", "cancelled"].includes(issue.status)).length;
  const running = runners.filter((run) => run.status === "running").length;

  const items: { name: View["name"]; icon: string; label: string; count?: number; hot?: boolean }[] = [
    { name: "inbox", icon: "inbox", label: "Inbox", count: inboxCount, hot: true },
    { name: "tasks", icon: "tasks", label: "Tasks", count: openTasks },
    { name: "projects", icon: "folder", label: "Projects" },
    { name: "milestones", icon: "flag", label: "Milestones", count: milestones.filter((m) => m.status === "open").length },
    { name: "artifacts", icon: "file", label: "Artifacts", count: artifacts.length },
    { name: "agents", icon: "bot", label: "Agents", count: running },
    { name: "skills", icon: "book", label: "Skills" },
    { name: "memory", icon: "spark", label: "Memory" },
    { name: "workflow", icon: "flow", label: "Workflow" },
    { name: "connectors", icon: "plug", label: "Connectors" },
    { name: "cost", icon: "coin", label: "Cost control" },
    { name: "prs", icon: "pr", label: "Pull requests", count: openPrs },
    { name: "activity", icon: "activity", label: "Activity" },
  ];

  const initial = workspaces.find((entry) => entry.id === workspace.id)?.name?.[0] ?? "H";

  /** What Lumi is told the person is looking at. */
  const lumiContext =
    view.name === "issue" && openIssue
      ? `Task ${openIssue.key} — ${openIssue.title}`
      : view.name === "tasks"
        ? "the board"
        : view.name;

  return (
    <div className={collapsed ? "shell collapsed" : "shell"}>
      <aside className={collapsed ? "rail collapsed" : "rail"}>
        <div className="brand" data-drag>
          {collapsed ? null : <Logo />}
          {collapsed ? null : <span className="name">Hulahoop</span>}
          <button
            className="ghost small rail-toggle"
            onClick={() => {
              setCollapsed((was) => {
                localStorage.setItem(RAIL_KEY, was ? "expanded" : "collapsed");
                return !was;
              });
            }}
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
              >
                <Icon name={item.icon} />
                {!collapsed ? <span className="label">{item.label}</span> : null}
                {!collapsed && item.count ? (
                  <span className={item.hot && item.count > 0 ? "tally hot" : "tally"}>{item.count}</span>
                ) : null}
              </button>
            );
          })}
        </nav>

        <footer className="ws-foot">
          <button
            className="ws-btn"
            onClick={() => setWsMenu(!wsMenu)}
            aria-haspopup="menu"
            aria-expanded={wsMenu}
            title={collapsed ? workspace.name : "Switch workspace"}
          >
            <span className="ws-av">{initial}</span>
            {!collapsed ? (
              <>
                <span className="ws-name">{workspace.name}</span>
                <Icon name="updown" size={13} />
              </>
            ) : null}
          </button>

          {wsMenu ? (
            <div className="ws-menu" role="menu">
              <div className="ws-head">Workspaces</div>
              {workspaces.map((entry) => (
                <button
                  key={entry.id}
                  className="ws-item"
                  role="menuitemradio"
                  aria-checked={entry.id === workspace.id}
                  onClick={() => void switchWorkspace(entry.id)}
                >
                  <span className="ws-av">{entry.name[0]}</span>
                  <span className="fill">{entry.name}</span>
                  {entry.id === workspace.id ? <Icon name="check" size={13} /> : null}
                </button>
              ))}
              <div className="ws-sep" />
              <button
                className="ws-item"
                role="menuitem"
                onClick={() => {
                  setWsMenu(false);
                  openSettings();
                }}
              >
                <Icon name="gear" size={14} />
                <span className="fill">Settings</span>
                <kbd>⌘,</kbd>
              </button>
              <button
                className="ws-item"
                role="menuitem"
                onClick={() => {
                  setWsMenu(false);
                  setPalette(false);
                  setCreatingWorkspace(true);
                }}
              >
                <Icon name="plus" size={14} />
                <span className="fill">Create workspace</span>
              </button>
              <div className="ws-sep" />
              <div className="ws-conn">
                {connection?.label ?? "this Mac"}
                <br />
                <span className="dim">{workspace.defaultPrefix} · issues without a project</span>
              </div>
              <button
                className="ws-item"
                role="menuitem"
                onClick={() => {
                  setWsMenu(false);
                  if (savedRemote()) {
                    useLocalServer();
                    setConnection(null);
                    setConnected(false);
                  }
                  setView({ name: "connect" });
                }}
              >
                <span className="fill">{savedRemote() ? "Use this Mac" : "Connect to a server…"}</span>
              </button>
              <div className="ws-sep" />
              <button
                className="ws-item"
                role="menuitem"
                onClick={() => {
                  setWsMenu(false);
                  // Hop to the other side of the current theme's family; the
                  // full choice of themes lives under Settings → Personal.
                  const current = themeOf(savedPalette());
                  const wantDark = resolvedTheme() === "light";
                  const next =
                    THEMES.find(
                      (theme) =>
                        theme.group === current.group &&
                        theme.kind === (wantDark ? "dark" : "light"),
                    ) ?? themeOf(wantDark ? "default-dark" : "default-light");
                  applyTheme(next.id);
                }}
              >
                <span className="fill">Switch appearance</span>
              </button>
            </div>
          ) : null}
        </footer>
      </aside>

      {palette ? (
        <Palette
          issues={paletteIssues ?? issues}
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
          <Inbox issues={issues} onOpen={(id) => setView({ name: "issue", id })} />
        )}

        {view.name === "projects" && (
          <Projects
            projects={projects}
            issues={issues}
            milestones={milestones}
            workspace={workspace}
            onChanged={reload}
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
            onOpenSettings={openPersonalSettings}
            onOpenConnectors={openConnectors}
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

        {view.name === "skills" && <Skills workspaceId={workspace.id} />}

        {view.name === "memory" && (
          <Memories
            workspaceId={workspace.id}
            projects={projects}
            onOpenTask={(id) => setView({ name: "issue", id })}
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
          />
        )}

        {view.name === "workflow" && <WorkflowScreen workspaceId={workspace.id} agents={agents} />}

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
            onNewArtifact={(issueId) => setNewArtifact({ issueId })}
            onOpenArtifact={(id) => {
              setOpenArtifactId(id);
              setView({ name: "artifacts" });
            }}
            onChanged={refresh}
            onDetail={setOpenDetail}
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

      </main>

      {settingsTab && (
        <Settings
          key={`${workspace.id}-${settingsTab}`}
          workspace={workspace}
          initialTab={settingsTab}
          onChanged={reload}
          onClose={closeSettings}
        />
      )}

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

      <Lumi
        workspace={workspace}
        context={lumiContext}
        open={lumi}
        onToggle={setLumi}
        onApplied={() => void refresh()}
        onOpenSettings={() => openSettings("workspace")}
      />
    </div>
  );
}

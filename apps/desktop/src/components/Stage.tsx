import type { Dispatch, ReactNode, SetStateAction } from "react";
import type { Agent, Project, Workspace } from "../api";
import type { View } from "../appView";
import type { TaskProposal } from "../proposals";
import type { Routine } from "../routineApi";
import { taskLoad } from "../taskLoad";
import type { usePush } from "../usePush";
import type { WorkspaceData } from "../useWorkspaceData";
import Agents from "../screens/Agents";
import Artifacts from "../screens/Artifacts";
import { Connectors } from "../screens/Connectors";
import Cost from "../screens/Cost";
import Inbox from "../screens/Inbox";
import Milestones from "../screens/Milestones";
import { Activity, Projects } from "../screens/Misc";
import PhoneSettings from "../screens/PhoneSettings";
import PullRequests from "../screens/PullRequests";
import Routines from "../screens/Routines";
import Skills from "../screens/Skills";
import Tasks from "../screens/Tasks";
import WorkflowScreen from "../screens/Workflow";

interface Props {
  view: View;
  setView: Dispatch<SetStateAction<View>>;
  workspace: Workspace;
  projects: Project[];
  agents: Agent[];
  error: string | null;
  reload: () => Promise<void>;
  logOut: () => Promise<void>;
  data: WorkspaceData;
  proposals: TaskProposal[];
  reloadProposals: () => Promise<void>;
  routines: Routine[];
  reloadRoutines: () => Promise<void>;
  push: ReturnType<typeof usePush>;
  phone: boolean;
  tablet: boolean;
  /** The project the filter names first, else the workspace's first project. */
  project: Project | null;
  notice: string | null;
  setNotice: Dispatch<SetStateAction<string | null>>;
  projectFilter: string[];
  setProjectFilter: Dispatch<SetStateAction<string[]>>;
  showDone: boolean;
  setShowDone: Dispatch<SetStateAction<boolean>>;
  pendingCreate: "project" | "milestone" | null;
  clearPendingCreate: () => void;
  openArtifactId: string | null;
  setOpenArtifactId: Dispatch<SetStateAction<string | null>>;
  agentFocus: { id: string; tab: "diff" | "tx" } | null;
  setAgentFocus: Dispatch<SetStateAction<{ id: string; tab: "diff" | "tx" } | null>>;
  clearAgentFocus: () => void;
  setCreatingTask: Dispatch<SetStateAction<boolean>>;
  setNewArtifact: Dispatch<SetStateAction<{ issueId?: string; milestoneId?: string } | null>>;
  setOpenDetail: Dispatch<SetStateAction<{ id: string; key: string; title: string } | null>>;
  setLumiFocus: Dispatch<SetStateAction<string | null>>;
  showLumi: () => void;
  openPersonalSettings: () => void;
  openConnectors: () => void;
  /** Drawn last inside the stage: the tablet's Lumi screen. */
  children?: ReactNode;
}

/** The page beside the rail: the screen the view names, with the notice above it. */
export default function Stage({
  view,
  setView,
  workspace,
  projects,
  agents,
  error,
  reload,
  logOut,
  data,
  proposals,
  reloadProposals,
  routines,
  reloadRoutines,
  push,
  phone,
  tablet,
  project,
  notice,
  setNotice,
  projectFilter,
  setProjectFilter,
  showDone,
  setShowDone,
  pendingCreate,
  clearPendingCreate,
  openArtifactId,
  setOpenArtifactId,
  agentFocus,
  setAgentFocus,
  clearAgentFocus,
  setCreatingTask,
  setNewArtifact,
  setOpenDetail,
  setLumiFocus,
  showLumi,
  openPersonalSettings,
  openConnectors,
  children,
}: Props) {
  const { issues, listFor, milestones, workflow, skills, artifacts, runners, doneCount, refresh, refreshQuietly, keepSkills, keepWorkflow } = data;
  return (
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

      {children}
    </main>
  );
}

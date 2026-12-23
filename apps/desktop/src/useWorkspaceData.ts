import { useCallback, useEffect, useRef, useState, type Dispatch, type SetStateAction } from "react";
import {
  loadArtifacts,
  loadDoneIssueCount,
  loadMilestones,
  loadOpenPullRequestCount,
  loadRecentRuns,
  loadSkills,
  loadWorkflow,
  loadWorkspaceIssues,
  type Artifact,
  type IssueSummary,
  type Milestone,
  type RecentRun,
  type Skill,
  type Workspace,
  type WorkflowDoc,
} from "./api";
import { touches, useReloadOnChange } from "./changes";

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

/** The workspace's lists and counts App holds for the rail and the screens, and how to reload them. */
export interface WorkspaceData {
  issues: IssueSummary[];
  /** The workspace whose tasks `issues` holds, so a switch never draws the old workspace's list. */
  listFor: string | null;
  /** `issues` as last landed holds done tasks too, so the palette need not load them. */
  listHasDone: boolean;
  milestones: Milestone[];
  workflow: WorkflowDoc | null;
  skills: Skill[];
  artifacts: Artifact[];
  runners: RecentRun[];
  doneCount: number;
  /** Open pull requests in the server's GitHub cache: the sidebar's count. */
  openPrs: number;
  refresh: () => Promise<void>;
  refreshQuietly: () => void;
  keepSkills: (from: string, list: Skill[]) => void;
  keepWorkflow: (from: string, saved: WorkflowDoc) => void;
}

interface Args {
  workspace: Workspace | null;
  includeDone: boolean;
  projectFilter: string[];
  setError: Dispatch<SetStateAction<string | null>>;
}

/** Loads the workspace's lists once, then again whenever the server says one of them changed. */
export function useWorkspaceData({ workspace, includeDone, projectFilter, setError }: Args): WorkspaceData {
  const [issues, setIssues] = useState<IssueSummary[]>([]);
  const [listFor, setListFor] = useState<string | null>(null);
  const [milestones, setMilestones] = useState<Milestone[]>([]);
  const [workflow, setWorkflow] = useState<WorkflowDoc | null>(null);
  const [skills, setSkills] = useState<Skill[]>([]);
  const [artifacts, setArtifacts] = useState<Artifact[]>([]);
  const [runners, setRunners] = useState<RecentRun[]>([]);
  const [doneCount, setDoneCount] = useState(0);
  const [openPrs, setOpenPrs] = useState(0);
  const [listHasDone, setListHasDone] = useState(false);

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
  }, [workspace, includeDone, projectFilter, setError]);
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

  // The rail and the board load once, then again when the server says something
  // they show has changed. A change that lands during a reload runs one more.
  useEffect(() => {
    void refresh();
  }, [refresh]);
  useReloadOnChange(refresh, (change) => touches(change, SHELL_TABLES));

  return {
    issues, listFor, listHasDone, milestones, workflow, skills, artifacts, runners, doneCount, openPrs,
    refresh, refreshQuietly, keepSkills, keepWorkflow,
  };
}

interface PaletteArgs {
  palette: boolean;
  workspace: Workspace | null;
  listFor: string | null;
  listHasDone: boolean;
}

/** Every task, done ones too, fetched when the palette opens so it can find them. */
export function usePaletteIssues({ palette, workspace, listFor, listHasDone }: PaletteArgs): {
  paletteIssues: IssueSummary[] | null;
  /** The palette's own load failed, so it searches only `issues`. */
  paletteFailed: boolean;
} {
  const [paletteIssues, setPaletteIssues] = useState<IssueSummary[] | null>(null);
  const [paletteFailed, setPaletteFailed] = useState(false);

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

  return { paletteIssues, paletteFailed };
}

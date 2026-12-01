import { useCallback, useEffect, useMemo, useState } from "react";
import { loadCostReport, type Agent, type CostReport, type IssueSummary, type Milestone, type RecentRun } from "./api";
import { touches, useReloadOnChange } from "./changes";
import { hasShell } from "./menu";
import { DISCONNECTED_STATUS, statusSummary, syncStatusMenu } from "./statusMenu";

/** What changes the month's spend, its budget or its plans. */
const COST_TABLES = ["runs", "cost_settings", "cost_plans"];

interface Props {
  /** The workspace on screen; null while connecting or signed out. */
  workspaceId: string | null;
  issues: IssueSummary[];
  runs: RecentRun[];
  agents: Agent[];
  milestones: Milestone[];
}

/**
 * Keeps the menu bar status in step with the workspace on screen. Only the
 * desktop shell has a menu bar, so a browser tab loads nothing for it.
 */
export function useStatusMenu({ workspaceId, issues, runs, agents, milestones }: Props): void {
  const shell = hasShell();
  const [report, setReport] = useState<{ workspaceId: string; report: CostReport } | null>(null);

  const loadReport = useCallback(async () => {
    if (!shell || !workspaceId) return;
    // A failed load keeps the last report; the next change tries again.
    const next = await loadCostReport(workspaceId, "mtd", null, null).catch(() => null);
    if (next) setReport({ workspaceId, report: next });
  }, [shell, workspaceId]);

  useEffect(() => {
    void loadReport();
  }, [loadReport]);
  useReloadOnChange(loadReport, (change) => touches(change, COST_TABLES), shell && workspaceId !== null);

  const summary = useMemo(() => {
    if (!workspaceId) return DISCONNECTED_STATUS;
    const month = report?.workspaceId === workspaceId ? report.report : null;
    return statusSummary({ issues, runs, agents, milestones, report: month, today: new Date() });
  }, [workspaceId, issues, runs, agents, milestones, report]);

  useEffect(() => {
    if (shell) syncStatusMenu(summary);
  }, [shell, summary]);
}

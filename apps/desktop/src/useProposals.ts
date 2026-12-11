import { useCallback, useEffect, useRef, useState } from "react";
import { touches, useReloadOnChange } from "./changes";
// Imported through the module, not defined beside it, so a test that stands in
// for `loadProposals` reaches the hook too.
import { loadProposals, type TaskProposal } from "./proposals";

const NONE: TaskProposal[] = [];

/**
 * A workspace's open proposals, loaded apart from the task list so a refusal
 * cannot fail the shell's refresh, and loaded again when the server says
 * proposals changed. A failed load keeps the last list.
 */
export function useProposals(workspaceId: string | null): { proposals: TaskProposal[]; reload: () => Promise<void> } {
  const [loaded, setLoaded] = useState<{ workspaceId: string | null; proposals: TaskProposal[] }>({
    workspaceId,
    proposals: NONE,
  });
  const ticket = useRef(0);

  const reload = useCallback(async () => {
    const mine = ++ticket.current;
    if (!workspaceId) return;
    try {
      const proposals = await loadProposals(workspaceId);
      if (mine === ticket.current) setLoaded({ workspaceId, proposals });
    } catch {
      // The Inbox still shows the task items; the next change or poll tries again.
    }
  }, [workspaceId]);

  useEffect(() => {
    void reload();
  }, [reload]);
  useReloadOnChange(reload, (change) => touches(change, ["task_proposals"]), workspaceId !== null);

  // Another workspace's list is never shown, not even until the new one lands.
  const proposals = loaded.workspaceId === workspaceId ? loaded.proposals : NONE;
  return { proposals, reload };
}

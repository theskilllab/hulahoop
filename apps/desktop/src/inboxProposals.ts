import { useCallback, useState } from "react";
import { acceptProposals, dismissProposals, type ProposalOutcome, type ProposalTask, type TaskProposal } from "./proposals";
import type { InboxFilter } from "./inbox";

const reason = (cause: unknown) => String(cause instanceof Error ? cause.message : cause);

/** "2 of 5 could not be accepted: <why>", or null when every one went through. */
function failures(outcomes: ProposalOutcome[], verb: string): string | null {
  const failed = outcomes.filter((outcome) => outcome.error);
  if (failed.length === 0) return null;
  return `${failed.length} of ${outcomes.length} could not be ${verb}: ${failed[0].error}`;
}

/**
 * The Inbox's handling of proposed tasks: which rows it shows, which proposals
 * are checked, and accepting or dismissing one or many. A decision refreshes
 * the proposals and the board, since an accept files a task.
 */
export function useProposalTriage({
  proposals,
  onProposalsChanged,
  onChanged,
  showToast,
}: {
  proposals: TaskProposal[];
  onProposalsChanged: () => Promise<void>;
  onChanged: () => void;
  showToast: (text: string, bad: boolean) => void;
}) {
  const [chosen, setFilter] = useState<InboxFilter>("all");
  const [checkedIds, setChecked] = useState<ReadonlySet<string>>(new Set());
  const [busy, setBusy] = useState(false);
  const [filed, setFiled] = useState<ProposalTask[]>([]);

  // With nothing proposed left, "Proposed" would list nothing: back to everything.
  if (proposals.length === 0 && chosen !== "all") setFilter("all");
  const filter: InboxFilter = proposals.length === 0 ? "all" : chosen;

  // A proposal another person decided is no longer listed, so no longer checked.
  const checked = new Set([...checkedIds].filter((id) => proposals.some((proposal) => proposal.id === id)));

  const check = useCallback((id: string, on: boolean) => {
    setChecked((current) => {
      const next = new Set(current);
      if (on) next.add(id);
      else next.delete(id);
      return next;
    });
  }, []);

  const checkAll = useCallback(
    (on: boolean) => setChecked(on ? new Set(proposals.map((proposal) => proposal.id)) : new Set()),
    [proposals],
  );

  const decide = useCallback(
    async (call: () => Promise<ProposalOutcome[]>, verb: string): Promise<ProposalOutcome[]> => {
      setBusy(true);
      try {
        const outcomes = await call();
        const decided = new Set(outcomes.filter((outcome) => !outcome.error).map((outcome) => outcome.id));
        setChecked((current) => new Set([...current].filter((id) => !decided.has(id))));
        const failed = failures(outcomes, verb);
        if (failed) showToast(failed, true);
        await onProposalsChanged();
        onChanged();
        return outcomes;
      } catch (cause) {
        showToast(reason(cause), true);
        return [];
      } finally {
        setBusy(false);
      }
    },
    [onProposalsChanged, onChanged, showToast],
  );

  const accept = useCallback(
    async (ids: string[], priority: string) => {
      const outcomes = await decide(() => acceptProposals(ids, priority), "accepted");
      const tasks = outcomes.flatMap((outcome) => (outcome.task ? [outcome.task] : []));
      setFiled(tasks);
    },
    [decide],
  );

  const dismiss = useCallback(
    async (ids: string[]) => {
      setFiled([]);
      const outcomes = await decide(() => dismissProposals(ids), "dismissed");
      const done = outcomes.filter((outcome) => !outcome.error).length;
      if (done > 0 && done === outcomes.length) showToast(`Dismissed ${done}`, false);
    },
    [decide, showToast],
  );

  return { filter, setFilter, checked, check, checkAll, busy, filed, accept, dismiss };
}

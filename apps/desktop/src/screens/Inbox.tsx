import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { loadPullRequests, type IssueSummary, type Project, type PullRequest, type WorkflowDoc } from "../api";
import Icon from "../Icon";
import PageHeader from "../PageHeader";
import DetailPane from "../components/DetailPane";
import InboxFilter from "../components/InboxFilter";
import InboxList from "../components/InboxList";
import InboxTaskPane from "../components/InboxTaskPane";
import LumiAskPane from "../components/LumiAskPane";
import ProposalBulkBar from "../components/ProposalBulkBar";
import ProposalFiled from "../components/ProposalFiled";
import ProposalPane from "../components/ProposalPane";
import PullRequestPane from "../components/PullRequestPane";
import SplitPane from "../components/SplitPane";
import { plural } from "../components/TaskBits";
import { useToast } from "../components/Toast";
import { useDetailPane } from "../detailPane";
import { entryId, inboxEntries, inboxItems, pullRequestOf, selectionAfter, type InboxEntry, type InboxItem } from "../inbox";
import { useProposalTriage } from "../inboxProposals";
import type { TaskProposal } from "../proposals";
import { useDevice } from "../useDevice";
import { LIST_REFRESH_MS } from "./PullRequests";

const reason = (cause: unknown) => String(cause instanceof Error ? cause.message : cause);

/**
 * What waits for a person, dealt with in place: an agent's or Lumi's question
 * answered, a stopped task resumed or moved, a pull request reviewed and merged,
 * a proposed task accepted or dismissed. An item leaves the list as soon as its
 * task no longer waits.
 */
export default function Inbox({
  issues,
  proposals,
  projects,
  workflow,
  onOpenTask,
  onOpenSettings,
  onChanged,
  onProposalsChanged,
  openId = null,
  onOpened,
}: {
  issues: IssueSummary[];
  /** The open tasks agents proposed. */
  proposals: TaskProposal[];
  /** Where a task's pending tool folders are found. */
  projects: Project[];
  workflow: WorkflowDoc | null;
  onOpenTask: (id: string) => void;
  /** Settings → Personal, where the GitHub token goes. */
  onOpenSettings: () => void;
  /** Something was answered, moved, reviewed or merged: the app should refresh. */
  onChanged: () => void;
  /** A proposal was accepted or dismissed: load them again. */
  onProposalsChanged: () => Promise<void>;
  /** An item to open, from a tapped notification; `onOpened` is called once it was dealt with, listed or not. */
  openId?: string | null;
  onOpened?: () => void;
}) {
  const items = useMemo(() => inboxItems(issues), [issues]);
  const [toast, showToast] = useToast();
  const triage = useProposalTriage({ proposals, onProposalsChanged, onChanged, showToast });
  const entries = useMemo(() => inboxEntries(issues, proposals, triage.filter), [issues, proposals, triage.filter]);
  const selected = useSelection(entries);
  const phone = useDevice() === "phone";
  const pane = useDetailPane("inbox");
  // A phone selects nothing until a row is tapped, and an opened item that
  // leaves the list closes its detail rather than showing the next one.
  const [openedId, setOpenedId] = useState<string | null>(null);
  // A closed tablet pane marks no row; the selection stays for when it opens.
  const shownId = phone ? (entries.some((entry) => entryId(entry) === openedId) ? openedId : null) : pane.open ? selected.id : null;
  const hasReview = items.some((item) => item.kind === "review");
  const { prs, seen, reload, remember } = useOpenPullRequests(hasReview, showToast);
  const count = (kind: InboxItem["kind"]) => items.filter((item) => item.kind === kind).length;

  const titleOf = useCallback(
    (status: string) => workflow?.sections.find((section) => section.status === status)?.title ?? status.replace(/_/g, " "),
    [workflow],
  );

  const changed = useCallback(
    (next?: PullRequest) => {
      if (next) remember(next);
      if (hasReview) void reload();
      onChanged();
    },
    [hasReview, reload, remember, onChanged],
  );

  function detail(entry: InboxEntry) {
    if (entry.kind !== "proposal") return taskDetail(entry);
    const { proposal } = entry;
    return (
      <ProposalPane
        key={proposal.id}
        proposal={proposal}
        projects={projects}
        busy={triage.busy}
        onOpenTask={onOpenTask}
        onAccept={(priority) => void triage.accept([proposal.id], priority)}
        onDismiss={() => void triage.dismiss([proposal.id])}
      />
    );
  }

  function taskDetail(item: InboxItem) {
    const pr = item.kind === "review" ? (prs && pullRequestOf(prs, item.issue)) ?? seen[item.issue.id] ?? null : null;
    if (pr) {
      return (
        <PullRequestPane
          key={pr.id}
          pr={pr}
          onOpenTask={onOpenTask}
          onOpenSettings={onOpenSettings}
          onChanged={changed}
          showToast={showToast}
        />
      );
    }
    if (item.kind === "review" && prs === null) return <div className="pr-skel" aria-busy="true" />;
    if (item.kind === "ask") {
      return (
        <LumiAskPane
          key={item.id}
          item={item}
          onOpenTask={onOpenTask}
          onChanged={() => changed()}
          onError={(message) => showToast(message, true)}
        />
      );
    }
    return (
      <InboxTaskPane
        key={item.id}
        item={item}
        projects={projects}
        titleOf={titleOf}
        onOpenTask={onOpenTask}
        onChanged={() => changed()}
        onError={(message) => showToast(message, true)}
      />
    );
  }

  const { select } = selected;
  const { show: showPane } = pane;
  const pick = useCallback(
    (id: string) => {
      select(id);
      showPane();
    },
    [select, showPane],
  );
  useOpenItem({ openId, items, open: phone ? setOpenedId : pick, showAll: triage.setFilter, onOpened });
  const current = entries.find((entry) => entryId(entry) === shownId);
  const filed = triage.filed.length > 0 ? <ProposalFiled tasks={triage.filed} onOpenTask={onOpenTask} /> : null;
  const proposed = proposals.length > 0 ? ` · ${proposals.length} proposed` : "";
  const checked = [...triage.checked];
  return (
    <section className="screen fill inbox">
      <PageHeader
        title="Inbox"
        subtitle={`${plural(count("question") + count("ask"), "question")} · ${count("stopped")} stopped · ${count("review")} to review${proposed}`}
      />
      {entries.length === 0 ? (
        <div className="empty-inbox">
          <Icon name="inbox" size={28} />
          <strong>Inbox zero</strong>
          <span className="dim">Agents and reviewers show up here when they need a person.</span>
        </div>
      ) : (
        <SplitPane
          label="Waiting for you"
          nodetail={!pane.open}
          pushed={{ open: phone && shownId !== null, onBack: () => setOpenedId(null), back: "Inbox" }}
          list={
            <>
              {phone || pane.closable ? filed : null}
              {proposals.length > 0 ? (
                <InboxFilter
                  filter={triage.filter}
                  onFilter={triage.setFilter}
                  total={items.length + proposals.length}
                  proposed={proposals.length}
                  allChecked={checked.length === proposals.length}
                  onCheckAll={triage.checkAll}
                />
              ) : null}
              {checked.length > 0 ? (
                <ProposalBulkBar
                  count={checked.length}
                  busy={triage.busy}
                  onAccept={(priority) => void triage.accept(checked, priority)}
                  onDismiss={() => void triage.dismiss(checked)}
                  onClear={() => triage.checkAll(false)}
                />
              ) : null}
              <InboxList
                entries={entries}
                selectedId={shownId}
                onSelect={phone ? setOpenedId : pick}
                checked={triage.checked}
                onCheck={triage.check}
              />
            </>
          }
          detail={
            <DetailPane closable={pane.closable} title="Inbox" label="Close Inbox detail" onClose={pane.close}>
              {phone || pane.closable ? null : filed}
              {current ? detail(current) : null}
            </DetailPane>
          }
        />
      )}
      {toast}
    </section>
  );
}

/**
 * Opens `openId` once, with every item shown, when the list holds it; an item
 * no longer listed leaves the list as it is. Either way `onOpened` is called.
 */
function useOpenItem({
  openId,
  items,
  open,
  showAll,
  onOpened,
}: {
  openId: string | null;
  items: InboxItem[];
  open: (id: string) => void;
  showAll: (filter: "all") => void;
  onOpened?: () => void;
}) {
  const handled = useRef<string | null>(null);

  useEffect(() => {
    if (openId === handled.current) return;
    handled.current = openId;
    if (!openId) return;
    showAll("all");
    if (items.some((item) => item.id === openId)) open(openId);
    onOpened?.();
  }, [openId, items, open, showAll, onOpened]);
}

/** The selected row: the first on open, and the one that takes its place when it leaves the list. */
function useSelection(entries: InboxEntry[]) {
  const [wanted, setWanted] = useState<string | null>(null);
  const lastIndex = useRef(0);
  const id = selectionAfter(entries, wanted, lastIndex.current);
  const index = entries.findIndex((entry) => entryId(entry) === id);

  useEffect(() => {
    if (index >= 0) lastIndex.current = index;
    if (id !== wanted) setWanted(id);
  }, [id, index, wanted]);

  return { id, select: setWanted };
}

/**
 * The open pull requests, loaded only while a task is in review. The last one
 * seen for each task is kept, so a pull request that just merged stays on
 * screen until its task leaves In review.
 */
function useOpenPullRequests(active: boolean, showToast: (text: string, bad: boolean) => void) {
  const [prs, setPrs] = useState<PullRequest[] | null>(null);
  const [seen, setSeen] = useState<Record<string, PullRequest>>({});
  const ticket = useRef(0);

  const remember = useCallback((pr: PullRequest) => {
    const task = pr.issue;
    if (task) setSeen((current) => ({ ...current, [task.id]: pr }));
  }, []);

  const reload = useCallback(async () => {
    const mine = ++ticket.current;
    try {
      const list = await loadPullRequests("OPEN");
      if (mine !== ticket.current) return;
      setPrs(list);
      setSeen((current) => {
        const next = { ...current };
        for (const pr of list) if (pr.issue) next[pr.issue.id] = pr;
        return next;
      });
    } catch (cause) {
      if (mine !== ticket.current) return;
      setPrs((current) => current ?? []);
      showToast(reason(cause), true);
    }
  }, [showToast]);

  useEffect(() => {
    if (!active) return;
    void reload();
    const timer = window.setInterval(() => void reload(), LIST_REFRESH_MS);
    return () => window.clearInterval(timer);
  }, [active, reload]);

  return { prs, seen, reload, remember };
}

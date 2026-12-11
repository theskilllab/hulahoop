import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { loadPullRequests, type IssueSummary, type Project, type PullRequest, type WorkflowDoc } from "../api";
import Icon from "../Icon";
import PageHeader from "../PageHeader";
import InboxList from "../components/InboxList";
import InboxTaskPane from "../components/InboxTaskPane";
import LumiAskPane from "../components/LumiAskPane";
import PullRequestPane from "../components/PullRequestPane";
import SplitPane from "../components/SplitPane";
import { plural } from "../components/TaskBits";
import { useToast } from "../components/Toast";
import { inboxItems, pullRequestOf, selectionAfter, type InboxItem } from "../inbox";
import { LIST_REFRESH_MS } from "./PullRequests";

const reason = (cause: unknown) => String(cause instanceof Error ? cause.message : cause);

/**
 * What waits for a person, dealt with in place: an agent's or Lumi's question
 * answered, a stopped task resumed or moved, a pull request reviewed and merged. An item
 * leaves the list as soon as its task no longer waits.
 */
export default function Inbox({
  issues,
  projects,
  workflow,
  onOpenTask,
  onOpenSettings,
  onChanged,
}: {
  issues: IssueSummary[];
  /** Where a task's pending tool folders are found. */
  projects: Project[];
  workflow: WorkflowDoc | null;
  onOpenTask: (id: string) => void;
  /** Settings → Personal, where the GitHub token goes. */
  onOpenSettings: () => void;
  /** Something was answered, moved, reviewed or merged: the app should refresh. */
  onChanged: () => void;
}) {
  const items = useMemo(() => inboxItems(issues), [issues]);
  const selected = useSelection(items);
  const hasReview = items.some((item) => item.kind === "review");
  const [toast, showToast] = useToast();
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

  function detail(item: InboxItem) {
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

  const current = items.find((item) => item.id === selected.id);
  return (
    <section className="screen fill inbox">
      <PageHeader
        title="Inbox"
        subtitle={`${plural(count("question") + count("ask"), "question")} · ${count("stopped")} stopped · ${count("review")} to review`}
      />
      {items.length === 0 ? (
        <div className="empty-inbox">
          <Icon name="inbox" size={28} />
          <strong>Inbox zero</strong>
          <span className="dim">Agents and reviewers show up here when they need a person.</span>
        </div>
      ) : (
        <SplitPane
          label="Waiting for you"
          list={<InboxList items={items} selectedId={selected.id} onSelect={selected.select} />}
          detail={current ? detail(current) : null}
        />
      )}
      {toast}
    </section>
  );
}

/** The selected item: the first on open, and the one that takes its place when it leaves the list. */
function useSelection(items: InboxItem[]) {
  const [wanted, setWanted] = useState<string | null>(null);
  const lastIndex = useRef(0);
  const id = selectionAfter(items, wanted, lastIndex.current);
  const index = items.findIndex((item) => item.id === id);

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

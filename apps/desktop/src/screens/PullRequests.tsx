import { useCallback, useEffect, useRef, useState } from "react";
import {
  loadConnections,
  loadGithubAccount,
  loadPullRequests,
  loadPullRequestSyncStatus,
  syncPullRequests,
  type GithubAccount,
  type PullRequest,
  type PullRequestFilter,
  type PullRequestSyncStatus,
} from "../api";
import { useBackControl } from "../backControl";
import { useDetailPane } from "../detailPane";
import Icon from "../Icon";
import { localTimes } from "../moments";
import { useOnePane } from "../onePane";
import PageHeader from "../PageHeader";
import DetailPane from "../components/DetailPane";
import { CiChip, ConflictChip, ReviewChip, age, checkingConflicts, stateClass } from "../components/PullRequestChips";
import PullRequestFilters from "../components/PullRequestFilters";
import PullRequestPane from "../components/PullRequestPane";
import { fmtWhen } from "../components/TaskBits";
import { useToast } from "../components/Toast";

/** The list refreshes from the server's cache on its own clock, never on the app's 2.5 s one. */
export const LIST_REFRESH_MS = 15_000;

/** While a merge's conflict check is open the server asks GitHub every few seconds, so the list follows it closely. */
export const CHECKING_REFRESH_MS = 3_000;

export const FILTERS: { value: PullRequestFilter; label: string }[] = [
  { value: "OPEN", label: "Open" },
  { value: "NEEDS_MY_REVIEW", label: "Needs my review" },
  { value: "MINE", label: "Mine" },
  { value: "BY_AGENTS", label: "By agents" },
  { value: "FAILING_CI", label: "Failing CI" },
  { value: "MERGED", label: "Merged" },
];

/** Where the GitHub token goes: Settings on the Mac, or the Mac itself where Settings cannot take one. */
function TokenHint({ onOpenSettings }: { onOpenSettings?: () => void }) {
  if (!onOpenSettings) return <p className="pr-tokenhint small">Add your GitHub token on your Mac to review and merge from here.</p>;
  return (
    <p className="pr-tokenhint small">
      Add your GitHub token to review and merge from here.{" "}
      <button type="button" className="link" onClick={onOpenSettings}>
        Settings → Personal
      </button>
    </p>
  );
}

/** Nothing can reach GitHub: what to connect, with the way there when this device has one. */
function NoAccess({ onOpenSettings, onOpenConnectors }: { onOpenSettings?: () => void; onOpenConnectors?: () => void }) {
  return (
    <div className="empty pr-noaccess">
      <strong>GitHub isn’t connected</strong>
      {onOpenSettings
        ? "Connect GitHub, or add your own GitHub token, to see your pull requests and the diffs agents are working on."
        : "Connect GitHub, or add your own GitHub token, on your Mac to see your pull requests and the diffs agents are working on."}
      {onOpenSettings ? (
        <span className="od-row pr-noaccess-actions">
          <button type="button" className="primary" onClick={onOpenSettings}>
            <Icon name="gear" size={14} />
            Settings → Personal
          </button>
          {onOpenConnectors ? (
            <button type="button" className="secondary" onClick={onOpenConnectors}>
              <Icon name="plug" size={14} />
              Open Connectors
            </button>
          ) : null}
        </span>
      ) : null}
    </div>
  );
}

/** The list's container: `showdetail` when a narrow window shows the one being read, `nodetail` when a tablet closed it. */
function splitClass(showDetail: boolean, nodetail: boolean) {
  return ["prsplit", showDetail ? "showdetail" : null, nodetail ? "nodetail" : null].filter(Boolean).join(" ");
}

const reason = (cause: unknown) => String(cause instanceof Error ? cause.message : cause);

/**
 * Pull requests across the workspace's GitHub repositories, from the server's
 * cache: a filtered list beside the one being read, with its diff, line
 * comments, review and merge.
 */
export default function PullRequests({
  onOpenTask,
  onOpenSettings,
  onOpenConnectors,
  onChanged,
}: {
  onOpenTask: (id: string) => void;
  /** Settings → Personal, where the GitHub token goes; without it (a phone) the hints send the person to their Mac. */
  onOpenSettings?: () => void;
  onOpenConnectors?: () => void;
  /** A merge or review moved a task: the app should refresh. */
  onChanged?: () => void;
}) {
  const [filter, setFilter] = useState<PullRequestFilter>("OPEN");
  const [prs, setPrs] = useState<PullRequest[] | null>(null);
  const [sync, setSync] = useState<PullRequestSyncStatus>({ syncedAt: null, problems: [] });
  // undefined: not known yet; null: no token.
  const [account, setAccount] = useState<GithubAccount | null | undefined>(undefined);
  const [error, setError] = useState<string | null>(null);
  const [selected, setSelected] = useState<PullRequest | null>(null);
  const [syncing, setSyncing] = useState(false);
  // Is the workspace's GitHub App connected? undefined: not known.
  const [appConnected, setAppConnected] = useState<boolean | undefined>(undefined);
  // Narrow windows show the list or the one being read, never both.
  const [showDetail, setShowDetail] = useState(false);
  const [toast, showToast] = useToast();
  const pane = useDetailPane("prs");
  const ticket = useRef(0);

  /** Resolves false when the list could not be reloaded (the error is shown above the list). */
  const refresh = useCallback(async (): Promise<boolean> => {
    const mine = ++ticket.current;
    try {
      const [list, status, who, connections] = await Promise.all([
        loadPullRequests(filter),
        loadPullRequestSyncStatus(),
        // The account and connections only decide what to suggest; the list does not wait on them.
        loadGithubAccount().catch(() => undefined),
        loadConnections().catch(() => undefined),
      ]);
      if (mine !== ticket.current) return true;
      setPrs(list);
      setSync(status);
      if (who !== undefined) setAccount(who);
      const app = connections?.find((row) => row.id === "github");
      if (app) setAppConnected(app.connected);
      setError(null);
      return true;
    } catch (cause) {
      if (mine !== ticket.current) return true;
      setPrs((current) => current ?? []);
      setError(reason(cause));
      return false;
    }
  }, [filter]);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  const checking = Boolean(prs?.some(checkingConflicts));
  useEffect(() => {
    const timer = window.setInterval(() => void refresh(), checking ? CHECKING_REFRESH_MS : LIST_REFRESH_MS);
    return () => window.clearInterval(timer);
  }, [refresh, checking]);

  async function syncNow() {
    setSyncing(true);
    try {
      await syncPullRequests();
      if (await refresh()) showToast("Pull requests are up to date");
      else showToast("Synced with GitHub, but the list could not reload", true);
    } catch (cause) {
      showToast(reason(cause), true);
    } finally {
      setSyncing(false);
    }
  }

  // A tablet shows the first one until the person picks another; the Mac waits for a pick.
  const picked = selected ?? (pane.closable ? (prs?.[0] ?? null) : null);
  // The selected one, as fresh as the list has it; kept when a filter or a merge drops it from the list.
  const current = (picked && prs?.find((pr) => pr.id === picked.id)) ?? picked;
  const selectedId = useRef<string | null>(null);
  selectedId.current = current?.id ?? null;

  const changed = useCallback(
    (next?: PullRequest) => {
      if (next) {
        setSelected(next);
        setPrs((list) => list?.map((pr) => (pr.id === next.id ? next : pr)) ?? list);
      }
      void refresh();
      onChanged?.();
    },
    [refresh, onChanged],
  );

  const onePane = useOnePane();
  const back = useCallback(() => {
    setShowDetail(false);
    // Back on the list, focus returns to the row that was open.
    window.requestAnimationFrame(() => {
      const id = selectedId.current;
      Array.from(document.querySelectorAll<HTMLElement>(".prrow"))
        .find((row) => row.dataset.pr === id)
        ?.focus();
    });
  }, []);

  useBackControl(back, showDetail && Boolean(current) && onePane);

  // Only when nothing can reach GitHub: no token, and the sync reports problems or the App is not connected.
  // A first sync that has not run yet is no reason.
  const noAccess =
    prs !== null &&
    prs.length === 0 &&
    filter === "OPEN" &&
    account === null &&
    (sync.problems.length > 0 || appConnected === false);

  return (
    <section className="screen fill prs">
      <PageHeader
        title="Pull requests"
        subtitle={sync.syncedAt ? `from GitHub · synced ${fmtWhen(sync.syncedAt)}` : "from GitHub"}
        actions={
          <button type="button" className="btn" onClick={() => void syncNow()} disabled={syncing}>
            <Icon name="refresh" size={14} />
            {syncing ? "Syncing…" : "Sync"}
          </button>
        }
      />

      {sync.problems.length > 0 || error ? (
        <div className="pr-problems" role="status">
          <Icon name="alert" size={14} />
          <ul>
            {error ? <li>{error}</li> : null}
            {sync.problems.map((problem) => (
              <li key={problem}>{localTimes(problem)}</li>
            ))}
          </ul>
        </div>
      ) : null}

      {account === null && !noAccess ? <TokenHint onOpenSettings={onOpenSettings} /> : null}

      {noAccess ? (
        <NoAccess onOpenSettings={onOpenSettings} onOpenConnectors={onOpenConnectors} />
      ) : (
        <div className={splitClass(showDetail && Boolean(current), !pane.open)}>
          <div className="prlist">
            <PullRequestFilters
              options={FILTERS}
              value={filter}
              onPick={(next) => {
                setPrs(null);
                setFilter(next);
              }}
            />
            <div className="pr-rows" aria-busy={prs === null || syncing}>
              {prs === null ? (
                Array.from({ length: 5 }, (_, index) => <div key={index} className="pr-skel" />)
              ) : prs.length === 0 ? (
                <div className="empty">
                  <strong>No pull requests here</strong>
                  Try another filter or sync with GitHub.
                </div>
              ) : (
                prs.map((pr) => (
                  <button
                    key={pr.id}
                    type="button"
                    className="prrow"
                    aria-current={pane.open && pr.id === current?.id}
                    data-pr={pr.id}
                    onClick={() => {
                      setSelected(pr);
                      setShowDetail(true);
                      pane.show();
                    }}
                  >
                    <span className={`pr-icon ${stateClass(pr)}`} aria-hidden="true">
                      <Icon name="pr" size={18} />
                    </span>
                    <span className="pr-main">
                      <span className="pr-title clamp-2">{pr.title}</span>
                      <span className="pr-meta">
                        <span>#{pr.number}</span>
                        <span>{pr.repoName.split("/")[1] ?? pr.repoName}</span>
                        <span>
                          {pr.authorLogin}
                          {pr.byAgent ? " (agent)" : ""}
                        </span>
                        <span>{age(pr.updatedAt)}</span>
                      </span>
                    </span>
                    <span className="pr-chips">
                      <ReviewChip pr={pr} />
                      <ConflictChip pr={pr} />
                      {pr.merged ? null : <CiChip state={pr.ciState} />}
                    </span>
                  </button>
                ))
              )}
            </div>
          </div>

          {pane.open ? (
            <div className="prdetail">
              <DetailPane closable={pane.closable} title="Pull request" label="Close Pull requests detail" onClose={pane.close}>
                {current ? (
                  <PullRequestPane
                    key={current.id}
                    pr={current}
                    onOpenTask={onOpenTask}
                    onOpenSettings={onOpenSettings}
                    onChanged={changed}
                    showToast={showToast}
                    onBack={pane.closable ? undefined : back}
                  />
                ) : (
                  <div className="empty pr-nodetail">
                    <strong>Select a pull request</strong>
                    Its diff and review actions appear here.
                  </div>
                )}
              </DetailPane>
            </div>
          ) : null}
        </div>
      )}
      {toast}
    </section>
  );
}

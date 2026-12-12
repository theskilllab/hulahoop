import { Fragment, useCallback, useEffect, useRef, useState } from "react";

import { loadAgentActivity, type ActivityLine, type AgentActivity } from "../api";
import { touches, useReloadOnChange } from "../changes";
import { Empty } from "../screens/AgentTabs";
import "./AgentLog.css";

const PAGE = 50;

/** The tables whose rows the server words the log from. */
const SOURCES = ["runs", "comments", "runner_jobs"];

const byNewest = (a: ActivityLine, b: ActivityLine) => Date.parse(b.at) - Date.parse(a.at);

/** The newest page merged into the lines already shown, so earlier pages stay. */
function merge(shown: ActivityLine[], newest: ActivityLine[]): ActivityLine[] {
  const fresh = new Set(newest.map((line) => line.id));
  return [...newest, ...shown.filter((line) => !fresh.has(line.id))].sort(byNewest);
}

const pad = (value: number) => String(value).padStart(2, "0");
const clock = (at: string) => {
  const time = new Date(at);
  return `${pad(time.getHours())}:${pad(time.getMinutes())}`;
};
const dayOf = (at: string) => new Date(at).toDateString();
const dayLabel = (at: string) =>
  dayOf(at) === new Date().toDateString() ? "Today" : new Date(at).toLocaleDateString(undefined, { month: "short", day: "numeric" });

/** An agent's activity log: a time and a sentence per step, newest first. */
export default function AgentLog({
  workspaceId,
  agentId,
  onOpen,
}: {
  workspaceId: string;
  agentId: string;
  onOpen: (line: ActivityLine) => void;
}) {
  const [log, setLog] = useState<AgentActivity | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  // The agent the shown lines belong to, so a late answer for another is dropped.
  const shownFor = useRef(`${workspaceId}/${agentId}`);

  const fetchPage = useCallback(
    async (before: string | undefined, apply: (page: AgentActivity) => void) => {
      const asked = `${workspaceId}/${agentId}`;
      try {
        const page = await loadAgentActivity(workspaceId, agentId, before, PAGE);
        if (shownFor.current === asked) apply(page);
      } catch (cause) {
        if (shownFor.current === asked) setFailure(cause instanceof Error ? cause.message : String(cause));
      }
    },
    [workspaceId, agentId],
  );

  useEffect(() => {
    shownFor.current = `${workspaceId}/${agentId}`;
    setLog(null);
    setFailure(null);
    void fetchPage(undefined, setLog);
  }, [workspaceId, agentId, fetchPage]);

  const reload = () =>
    fetchPage(undefined, (page) =>
      setLog((shown) => {
        if (!shown) return page;
        const lines = merge(shown.lines, page.lines);
        // Earlier pages already loaded keep their own answer to "more".
        return { lines, more: lines.length > page.lines.length ? shown.more : page.more };
      }),
    );
  useReloadOnChange(reload, (change) => touches(change, SOURCES));

  const showEarlier = (oldest: ActivityLine) =>
    fetchPage(oldest.at, (page) =>
      setLog((shown) => ({ lines: merge(shown?.lines ?? [], page.lines), more: page.more })),
    );

  if (failure) return <p className="err">{failure}</p>;
  if (!log) return null;
  if (!log.lines.length) return <Empty title="No runs yet">What this agent does is listed here, turn by turn.</Empty>;

  return (
    <div className="agent-activity">
      <ul className="agent-log">
        {log.lines.map((line, index) => (
          <Fragment key={line.id}>
            {index === 0 || dayOf(log.lines[index - 1].at) !== dayOf(line.at) ? (
              <li className="agent-activity-day">{dayLabel(line.at)}</li>
            ) : null}
            <li>
              <button type="button" onClick={() => onOpen(line)}>
                <time dateTime={line.at}>{clock(line.at)}</time>
                <span className={line.failed ? "bad" : undefined}>{line.text}</span>
              </button>
            </li>
          </Fragment>
        ))}
      </ul>
      {log.more ? (
        <button type="button" className="agent-activity-more" onClick={() => void showEarlier(log.lines[log.lines.length - 1])}>
          Show earlier
        </button>
      ) : null}
    </div>
  );
}

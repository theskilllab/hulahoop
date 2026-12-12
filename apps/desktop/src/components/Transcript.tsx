import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { loadTranscript } from "../api";
import { concerns, FALLBACK_POLL_MS, onWorkspaceChange, touches } from "../changes";
import { RunStatusChip, plural } from "./TaskBits";
import TranscriptRows, { runningTool, toRows, type Keyed } from "./TranscriptRows";
import "./Transcript.css";

/** How soon a failed read is tried again. */
const RETRY_MS = 3000;

/**
 * A run's transcript, normalized across harnesses: the prompt, thinking,
 * the agent's words and every tool call. While the run is live it polls for
 * new lines and keeps the view pinned to the bottom unless you scrolled up.
 */
export default function Transcript({
  runId,
  runStatus,
  agentName,
  issueKey,
  credentialSource = null,
}: {
  runId: string;
  runStatus: string;
  agentName: string;
  issueKey: string;
  /** What the run signed in with, such as `Claude subscription` or `host login`. */
  credentialSource?: string | null;
}) {
  const [entries, setEntries] = useState<Keyed[]>([]);
  const arrived = useRef(0);
  const [live, setLive] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [loaded, setLoaded] = useState(false);
  const [expandAll, setExpandAll] = useState(false);
  const cursor = useRef(0);
  const root = useRef<HTMLDivElement>(null);
  const stick = useRef(true);

  useEffect(() => {
    let alive = true;
    let timer: number | undefined;
    let failures = 0;
    // One read at a time; news that arrives during a read runs one more after it.
    let reading = false;
    let more = false;
    cursor.current = 0;
    arrived.current = 0;
    setEntries([]);
    setLoaded(false);
    async function tick() {
      if (reading) {
        more = true;
        return;
      }
      reading = true;
      try {
        await read();
      } finally {
        reading = false;
      }
      if (more && alive) {
        more = false;
        void tick();
      }
    }
    async function read() {
      window.clearTimeout(timer);
      try {
        // Catch up in pages: the server sends at most a few hundred lines a call.
        for (let page = 0; page < 20; page++) {
          const next = await loadTranscript(runId, cursor.current);
          if (!alive) return;
          const scroller = root.current?.closest(".side-panel-body");
          if (scroller) stick.current = scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 48;
          if (next.entries.length) {
            const keyed = next.entries.map((entry) => ({ ...entry, key: arrived.current++ }));
            setEntries((list) => [...list, ...keyed]);
          }
          failures = 0;
          cursor.current = next.lastSeq;
          setLive(next.live);
          setError(null);
          if (next.entries.length < 500) {
            setLoaded(true);
            // New lines are announced; this is only the net under a missed one.
            if (next.live) timer = window.setTimeout(tick, FALLBACK_POLL_MS);
            return;
          }
        }
        // Still catching up on a long transcript: keep going.
        more = true;
      } catch (cause) {
        if (!alive) return;
        setError(cause instanceof Error ? cause.message : String(cause));
        setLoaded(true);
        // Give up after a few misses in a row; reopening the transcript retries.
        if (++failures < 5) timer = window.setTimeout(tick, RETRY_MS);
      }
    }
    void tick();
    // New transcript lines, and the run ending, are both announced for this run.
    const stop = onWorkspaceChange((change) => {
      const mine = touches(change, ["run_events", "runs"]) && concerns(change.runIds, runId);
      if (change.reloadAll || mine) void tick();
    });
    return () => {
      alive = false;
      stop();
      window.clearTimeout(timer);
    };
  }, [runId]);

  useLayoutEffect(() => {
    if (!stick.current) return;
    const scroller = root.current?.closest(".side-panel-body");
    if (scroller) scroller.scrollTop = scroller.scrollHeight;
  }, [entries]);

  const rows = useMemo(() => toRows(entries), [entries]);
  const toolCalls = entries.filter((entry) => entry.kind === "tool_call").length;
  const turns = entries.filter((entry) => entry.kind === "text").length;
  const phase = live ? (runStatus === "queued" ? "queued" : "running") : runStatus === "running" ? "succeeded" : runStatus;
  const running = phase === "running" ? runningTool(rows) : null;

  return (
    <div className="transcript" ref={root}>
      <div className="tx-bar">
        <NowLine phase={phase} loaded={loaded} agentName={agentName} running={running} />
        <span className="tx-cnt">
          {plural(turns, "turn")} · {plural(toolCalls, "tool call")}
          {credentialSource ? ` · Credential: ${credentialSource}` : null}
        </span>
        <button type="button" className="btn" aria-pressed={expandAll} onClick={() => setExpandAll((pressed) => !pressed)}>
          {expandAll ? "Collapse tool output" : "Expand tool output"}
        </button>
      </div>
      {error ? <p className="error">{error}</p> : null}
      {loaded && entries.length === 0 && !error && phase !== "running" ? (
        <p className="tx-note dim">{phase === "queued" ? "Waiting for the agent's first words…" : "This run left no transcript."}</p>
      ) : null}
      <TranscriptRows
        rows={rows}
        live={live}
        expandAll={expandAll}
        issueKey={issueKey}
        agentName={agentName}
        working={phase === "running" && loaded && !running}
      />
    </div>
  );
}

/** How an ended run ended, after the agent's name. */
const ENDINGS: Record<string, string> = {
  succeeded: "finished",
  failed: "failed",
  cancelled: "was cancelled",
  timed_out: "timed out",
};

/** What the agent is doing now, or how its run ended. */
function NowLine({
  phase,
  loaded,
  agentName,
  running,
}: {
  phase: string;
  loaded: boolean;
  agentName: string;
  running: { tool: string; target: string } | null;
}) {
  const name = <strong>{agentName}</strong>;
  // Until the first read, an ended run must not flash "Thinking…".
  if (!loaded) return <div className="tx-now">{name}</div>;
  if (phase === "running") {
    return (
      <div className="tx-now">
        <span className="pulse" aria-hidden="true" />
        <span className="truncate">
          {name}{" "}
          {running ? (
            <>
              Running {running.tool}: <code>{running.target}</code>
            </>
          ) : (
            "Thinking…"
          )}
        </span>
      </div>
    );
  }
  return (
    <div className="tx-now">
      <RunStatusChip status={phase} />
      <span className="truncate">
        {name} {phase === "queued" ? "is waiting to start" : (ENDINGS[phase] ?? "ended")}
      </span>
    </div>
  );
}

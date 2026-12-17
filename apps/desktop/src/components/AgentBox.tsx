import type { ReactNode } from "react";
import type { Agent, Issue } from "../api";
import Icon from "../Icon";
import { useRunnerOnline } from "../runnerCapacity";
import { Avatar, BotIcon, isLiveRun, isWaiting, RunStatusChip, shownStatus, waitDetail, waitingFor } from "./TaskBits";
import "./AgentBox.css";

type Props = {
  issue: Issue;
  /** The roster, to name the live run's agent. */
  agents: Agent[];
  /** Whether another action on the task is still going. */
  busy: boolean;
  /** Starts the agent the workflow names next. */
  onStart: () => void;
  /** Opens the agent's live view; without it the box only shows who works. */
  onOpenLiveView?: (agentId: string) => void;
};

/**
 * The task panel's agent box: it follows the live run when one is going, and
 * on a task in To do offers to start the agent the workflow names next. It
 * renders nothing when it has neither to offer.
 */
export default function AgentBox({ issue, agents, busy, onStart, onOpenLiveView }: Props) {
  const runnerOnline = useRunnerOnline();
  const live = issue.currentRun && isLiveRun(issue.currentRun.status) ? issue.currentRun : null;

  if (live) {
    const name = agents.find((agent) => agent.id === live.agentId)?.name ?? "Agent";
    const line = isWaiting(live) ? (waitingFor(live, runnerOnline) ?? waitFallback(live.status)) : "Working on this now.";
    return (
      <Frame
        name={name}
        chip={<RunStatusChip status={shownStatus(live)} />}
        line={line}
        hint={waitDetail(live, runnerOnline)}
      >
        {onOpenLiveView ? (
          <button type="button" className="btn" onClick={() => onOpenLiveView(live.agentId)}>
            <BotIcon />
            Open live view
          </button>
        ) : null}
      </Frame>
    );
  }

  const next = issue.nextAgent;
  if (issue.status !== "todo" || !next || isCapped(issue)) return null;
  return (
    <Frame name={next.name} line={`The workflow names ${next.name} next.`}>
      <button type="button" className="primary" disabled={busy} onClick={onStart}>
        <Icon name="play" size={14} />
        Start agent
      </button>
    </Frame>
  );
}

/** What a waiting run's line says before the server has given a reason. */
function waitFallback(status: string): string {
  return status === "queued" ? "Queued. It starts when the runner has room." : "Waiting for build room.";
}

/** At the run cap no agent starts until a person allows more; the panel's
 *  actions explain that. */
function isCapped(issue: Issue): boolean {
  const limit = issue.runLimit ?? 0;
  return limit > 0 && (issue.runsSinceCap ?? 0) >= limit;
}

/** The box itself: who, how it stands, one line and the button. `hint` is the
 *  line's tooltip: the figures behind why a waiting run waits. */
function Frame({
  name,
  chip,
  line,
  hint,
  children,
}: {
  name: string;
  chip?: ReactNode;
  line: string;
  hint?: string | null;
  children: ReactNode;
}) {
  return (
    <section className="agent-box" aria-label="Agent">
      <div className="agent-box-head">
        <Avatar name={name} kind="agent" size="sm" />
        <strong>{name}</strong>
        {chip}
      </div>
      <p className="agent-box-line" title={hint ?? undefined}>
        {line}
      </p>
      {children}
    </section>
  );
}

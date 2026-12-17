import Icon from "../Icon";
import type { SelectOption } from "./Select";

/** Small, shared pieces for anything that draws a task or a run. */

export const PRIORITIES = ["urgent", "high", "medium", "low"] as const;
export type Priority = (typeof PRIORITIES)[number];

export function priorityLabel(priority: string): string {
  const value = priority === "med" ? "medium" : priority;
  return value ? value[0].toUpperCase() + value.slice(1) : "Medium";
}

/** The priority a task ranks by in the queue: a sub-task's parent's, else its own. */
export function shownPriority(issue: { priority: string; parent?: { priority?: string } | null }): string {
  return issue.parent?.priority ?? issue.priority;
}

/** Urgent is a red warning triangle; the rest are three bars, lit by rank. */
export function PriorityIcon({ priority }: { priority: string }) {
  const value = priority === "med" ? "medium" : priority;
  const label = `Priority: ${priorityLabel(value)}`;
  if (value === "urgent") {
    return (
      <span className="prio urgent" title={label} role="img" aria-label={label}>
        <Icon name="alert" size={13} />
      </span>
    );
  }
  const lit = value === "high" ? 3 : value === "low" ? 1 : 2;
  return (
    <span className="prio bars" title={label} role="img" aria-label={label}>
      {[1, 2, 3].map((bar) => (
        <i key={bar} className={bar <= lit ? "on" : undefined} />
      ))}
    </span>
  );
}

/** The prototype's robot: the one mark for an agent, wherever one appears. */
export function BotIcon({ size = 14 }: { size?: number }) {
  return <Icon name="bot" size={size} />;
}

/**
 * An initial in a circle for people; an agent is the robot in a rounded,
 * accent-tinted square, like the prototype's `.av.bot`.
 */
export function Avatar({ name, kind, size = "md" }: { name: string; kind?: "agent" | "lumi" | "human" | "server"; size?: "sm" | "md" }) {
  const initial = (name.trim()[0] ?? "?").toUpperCase();
  return (
    <span className={`av ${kind ?? "human"} ${size}`} aria-hidden="true">
      {kind === "agent" ? <BotIcon size={size === "sm" ? 10 : 14} /> : initial}
    </span>
  );
}

/// The prototype's status glyphs (`sg()`), shape for shape: a dashed ring for
/// backlog, a ring for todo, half filled for in progress, a bar for blocked, a
/// dot for in review, and a filled check for done. Colours live in `.sg`.
const STATUS_GLYPHS: Record<string, string> = {
  backlog: '<circle cx="12" cy="12" r="8" stroke-dasharray="3 3"/>',
  todo: '<circle cx="12" cy="12" r="8"/>',
  in_progress: '<circle cx="12" cy="12" r="8"/><path d="M12 4a8 8 0 010 16z" fill="currentColor"/>',
  blocked: '<circle cx="12" cy="12" r="8"/><path d="M8.5 12h7"/>',
  in_review: '<circle cx="12" cy="12" r="8"/><circle cx="12" cy="12" r="3" fill="currentColor"/>',
  done: '<circle cx="12" cy="12" r="8" fill="currentColor"/><path class="sg-check" d="M8.5 12.3l2.5 2.5 4.5-5"/>',
  // The prototype has no cancelled state; a crossed ring keeps it apart from todo.
  cancelled: '<circle cx="12" cy="12" r="8"/><path d="M9.5 9.5l5 5M14.5 9.5l-5 5"/>',
};

export function StatusIcon({ status, size = 16 }: { status: string; size?: number }) {
  return (
    <svg
      className={`sg ${status}`}
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.75}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      dangerouslySetInnerHTML={{ __html: STATUS_GLYPHS[status] ?? STATUS_GLYPHS.todo }}
    />
  );
}

const RUN_STATUS: Record<string, { label: string; tone: string }> = {
  queued: { label: "Queued", tone: "" },
  waiting: { label: "Waiting for room", tone: "warn" },
  running: { label: "Working now", tone: "info" },
  succeeded: { label: "Completed", tone: "ok" },
  failed: { label: "Failed", tone: "bad" },
  cancelled: { label: "Cancelled", tone: "" },
  timed_out: { label: "Timed out", tone: "warn" },
};

export function RunStatusChip({ status }: { status: string }) {
  const entry = RUN_STATUS[status] ?? { label: status.replace(/_/g, " "), tone: "" };
  return (
    <span className={`chip ${entry.tone}`.trim()}>
      {status === "running" ? <span className="pulse" aria-hidden="true" /> : null}
      {entry.label}
    </span>
  );
}

/** The status a run's chip shows: `waiting` for a running run that waits for
 *  build room, since "Working now" would contradict its reason. */
export function shownStatus(run: { status: string; waitingForRoom?: boolean }): string {
  return run.status === "running" && run.waitingForRoom ? "waiting" : run.status;
}

export function isLiveRun(status: string | null | undefined): boolean {
  return status === "running" || status === "queued";
}

/** The dot beside a task with a live run: blue and pulsing while an agent
 *  works, amber and still while its run waits, queued or for build room. Why
 *  it waits is the dot's tooltip; the task's own page says it in full. */
export function RunDot({
  run,
  runnerOnline,
}: {
  run: Waiting | null | undefined;
  runnerOnline: boolean;
}) {
  if (!isLiveRun(run?.status)) return null;
  if (isWaiting(run)) {
    const queued = run?.status === "queued";
    return (
      <span
        className="queued-dot"
        title={waitingFor(run, runnerOnline) ?? (queued ? "Queued" : "Waiting for build room")}
        aria-label={queued ? "Agent queued" : "Agent waiting for build room"}
      />
    );
  }
  return <span className="pulse running-dot" title="An agent is working on this" aria-label="Agent working" />;
}

type Waiting = {
  status: string;
  waitReason?: string | null;
  waitDetail?: string | null;
  waitUntil?: string | null;
  waitingForRoom?: boolean;
};

/** True while a run waits: queued, or running and waiting for build room. The
 *  server sets `waitingForRoom` only on a running run. */
export function isWaiting(run: Waiting | null | undefined): boolean {
  return run?.status === "queued" || run?.waitingForRoom === true;
}

/** Why a waiting run has not started yet, when the server said; nothing for a
 *  run that is going or over, nor while no runner reports (`runnerOnline`
 *  false), since only a polling runner keeps the reason fresh. A run held
 *  until a retry says when, in the person's own time: the server cannot know
 *  their time zone. */
export function waitingFor(run: Waiting | null | undefined, runnerOnline: boolean, now = Date.now()): string | null {
  if (!runnerOnline || !run || !isWaiting(run)) return null;
  const retry = retryAt(run, now);
  if (retry) return `Tries again at ${retry.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" })}`;
  return run.waitReason || null;
}

/** The figures behind `waitingFor`'s sentence, for its tooltip; nothing when
 *  that sentence is a retry time or is not shown. */
export function waitDetail(run: Waiting | null | undefined, runnerOnline: boolean, now = Date.now()): string | null {
  if (!runnerOnline || !run || !isWaiting(run) || retryAt(run, now)) return null;
  return run.waitDetail || null;
}

/** When a held run tries again, while that is still ahead of `now`. */
function retryAt(run: Waiting, now: number): Date | null {
  if (!run.waitUntil) return null;
  const at = new Date(run.waitUntil);
  return at.getTime() > now ? at : null;
}

export function fmtTokens(value: number): string {
  if (value >= 1_000_000) return `${(value / 1_000_000).toFixed(1).replace(/\.0$/, "")}M`;
  if (value >= 1_000) return `${Math.round(value / 1_000)}k`;
  return String(value);
}

export function fmtUsd(value: number): string {
  return `$${value < 10 ? value.toFixed(2) : value.toFixed(0)}`;
}

export function fmtDuration(from: string | null | undefined, to: string | null | undefined): string | null {
  if (!from) return null;
  const ms = (to ? Date.parse(to) : Date.now()) - Date.parse(from);
  if (!Number.isFinite(ms) || ms < 0) return null;
  const minutes = Math.round(ms / 60_000);
  if (minutes < 1) return `${Math.max(1, Math.round(ms / 1000))} s`;
  if (minutes < 60) return `${minutes} min`;
  return `${Math.floor(minutes / 60)} h ${minutes % 60} min`;
}

/** `Nov 16 · 14:10`, or `14:10` today. */
export function fmtWhen(iso: string | null | undefined): string {
  if (!iso) return "";
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return "";
  const time = date.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
  if (date.toDateString() === new Date().toDateString()) return time;
  return `${date.toLocaleDateString(undefined, { month: "short", day: "numeric" })} · ${time}`;
}

/** `Nov 16` for a `YYYY-MM-DD` due date, read as a calendar day. */
export function fmtDue(day: string | null | undefined): string {
  if (!day) return "";
  const [year, month, date] = day.split("-").map(Number);
  if (!year || !month || !date) return day;
  return new Date(year, month - 1, date).toLocaleDateString(undefined, { month: "short", day: "numeric" });
}

export function isOverdue(day: string | null | undefined): boolean {
  if (!day) return false;
  const today = new Date();
  const local = `${today.getFullYear()}-${String(today.getMonth() + 1).padStart(2, "0")}-${String(today.getDate()).padStart(2, "0")}`;
  return day < local;
}

export function plural(count: number, word: string, many = `${word}s`): string {
  return `${count} ${count === 1 ? word : many}`;
}

/** An English ordinal: 1st, 2nd, 3rd, 4th, 11th, 21st. */
export function ordinal(n: number): string {
  const teen = n % 100 >= 11 && n % 100 <= 13;
  const suffix = teen ? "th" : (["th", "st", "nd", "rd"][n % 10] ?? "th");
  return `${n}${suffix}`;
}

/** "5th turn", with " of 6" added only within two turns of the status's limit,
 *  so a task going round in rework is seen before it is stopped. */
export function turnLine(turnNumber: number, turnLimit?: number | null): string {
  const near = turnLimit != null && turnNumber >= turnLimit - 1;
  return near ? `${ordinal(turnNumber)} turn of ${turnLimit}` : `${ordinal(turnNumber)} turn`;
}

/** The turn the task's status is on; nothing when the server says no line applies. */
export function TurnLine({ issue }: { issue: { turnNumber?: number | null; turnLimit?: number | null } }) {
  if (issue.turnNumber == null) return null;
  return (
    <span className="turn-line" title="The turn this status is on">
      {turnLine(issue.turnNumber, issue.turnLimit)}
    </span>
  );
}

/** A select's value for an assignee: `""`, `human:me` or `agent:<id>`. */
export function assigneeKey(assignee: { type: string; id: string } | null | undefined): string {
  return assignee ? `${assignee.type}:${assignee.id}` : "";
}

export function parseAssigneeKey(key: string): { assigneeType: "human" | "agent" | null; assigneeId: string | null } {
  if (!key) return { assigneeType: null, assigneeId: null };
  const [type, ...rest] = key.split(":");
  return { assigneeType: type === "agent" ? "agent" : "human", assigneeId: rest.join(":") };
}

/** Unassigned, You, then the agents. Agents assign themselves when they pick a task up. */
export function assigneeChoices(agents: { id: string; name: string }[]): SelectOption[] {
  return [
    { value: "", label: "Unassigned" },
    { value: "human:me", label: "You" },
    ...agents.map((agent) => ({ value: `agent:${agent.id}`, label: agent.name })),
  ];
}

export const priorityChoices: SelectOption[] = PRIORITIES.map((value) => ({ value, label: priorityLabel(value) }));

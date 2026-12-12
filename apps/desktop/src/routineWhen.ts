/** When a routine runs next, and when a firing ran, in words and in the workspace's zone. */
import type { Routine, RoutineFiring } from "./routineApi";

interface DayAndTime {
  /** Days since the epoch of the calendar date in the zone. */
  day: number;
  year: string;
  weekday: string;
  date: string;
  month: string;
  time: string;
}

/** A formatter for `zone`; a zone this browser does not know reads as UTC, as the server does. */
function formatter(zone: string): Intl.DateTimeFormat {
  const options: Intl.DateTimeFormatOptions = {
    weekday: "short",
    day: "numeric",
    month: "short",
    year: "numeric",
    hour: "2-digit",
    minute: "2-digit",
    hourCycle: "h23",
  };
  try {
    return new Intl.DateTimeFormat("en-GB", { ...options, timeZone: zone });
  } catch {
    return new Intl.DateTimeFormat("en-GB", { ...options, timeZone: "UTC" });
  }
}

function inZone(at: Date, format: Intl.DateTimeFormat): DayAndTime {
  const parts = Object.fromEntries(format.formatToParts(at).map((part) => [part.type, part.value]));
  const monthIndex = Number(new Intl.DateTimeFormat("en-GB", { month: "numeric", timeZone: format.resolvedOptions().timeZone }).format(at)) - 1;
  return {
    day: Date.UTC(Number(parts.year), monthIndex, Number(parts.day)) / 86_400_000,
    year: parts.year,
    weekday: parts.weekday,
    date: parts.day,
    month: parts.month,
    time: `${parts.hour}:${parts.minute}`,
  };
}

const NEAR_DAYS: Record<number, string> = { [-1]: "Yesterday", 0: "Today", 1: "Tomorrow" };

/** `at` as "Today, 18:00", "Tomorrow, 18:00", "Mon 14 Dec, 09:00" or with the year when it is another one. */
export function whenText(at: string, zone: string, now: Date): string {
  const format = formatter(zone);
  const when = inZone(new Date(at), format);
  const today = inZone(now, format);
  const near = NEAR_DAYS[when.day - today.day];
  if (near) return `${near}, ${when.time}`;
  const year = when.year === today.year ? "" : ` ${when.year}`;
  return `${when.weekday} ${when.date} ${when.month}${year}, ${when.time}`;
}

/** When the routine runs next, or why it does not. */
export function nextRunText(routine: Pick<Routine, "active" | "nextRunAt" | "timeZone">, now: Date): string {
  if (!routine.active) return "Stopped";
  if (!routine.nextRunAt) return "Not scheduled";
  return whenText(routine.nextRunAt, routine.timeZone, now);
}

/** When a firing started, in `zone`. */
export function firingText(firing: Pick<RoutineFiring, "startedAt">, zone: string, now: Date): string {
  return whenText(firing.startedAt, zone, now);
}

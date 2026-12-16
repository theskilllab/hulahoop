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

/** The two formatters a zone needs: the parts shown, and the month as a number for date arithmetic. */
interface ZoneFormats {
  parts: Intl.DateTimeFormat;
  month: Intl.DateTimeFormat;
}

const PARTS_OPTIONS: Intl.DateTimeFormatOptions = {
  weekday: "short",
  day: "numeric",
  month: "short",
  year: "numeric",
  hour: "2-digit",
  minute: "2-digit",
  hourCycle: "h23",
};

// Building a formatter is costly and the Routines screen shows dozens of times per render; zones are few.
const FORMATS = new Map<string, ZoneFormats>();

/**
 * The formatters for `zone`, built once per zone for the life of the page. A zone this browser
 * does not know reads as UTC, as the server does, and shares the UTC entry.
 */
function formats(zone: string): ZoneFormats {
  const cached = FORMATS.get(zone);
  if (cached) return cached;
  const entry = build(zone) ?? formats("UTC");
  FORMATS.set(zone, entry);
  const resolved = entry.parts.resolvedOptions().timeZone;
  if (!FORMATS.has(resolved)) FORMATS.set(resolved, entry);
  return entry;
}

/** Both formatters for `zone`, or `undefined` when the browser does not know the zone. */
function build(zone: string): ZoneFormats | undefined {
  let parts: Intl.DateTimeFormat;
  try {
    parts = new Intl.DateTimeFormat("en-GB", { ...PARTS_OPTIONS, timeZone: zone });
  } catch {
    return undefined;
  }
  return { parts, month: new Intl.DateTimeFormat("en-GB", { month: "numeric", timeZone: zone }) };
}

function inZone(at: Date, formats: ZoneFormats): DayAndTime {
  const parts = Object.fromEntries(formats.parts.formatToParts(at).map((part) => [part.type, part.value]));
  const monthIndex = Number(formats.month.format(at)) - 1;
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
  const zoneFormats = formats(zone);
  const when = inZone(new Date(at), zoneFormats);
  const today = inZone(now, zoneFormats);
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

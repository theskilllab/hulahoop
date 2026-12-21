/**
 * The server writes a moment in a sentence a person reads as a token,
 * `{at:2026-12-21T14:32:00Z}`, never as a clock time (`moments::moment`).
 * The app words it here, in the clock of the device showing it, so a stored
 * text reads right on any device and after a zone change.
 */
const MOMENT = /\{at:(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z)\}/g;

/** `text` with every moment token worded in the device's zone and 12 or 24
 *  hour habit; a moment on another local day than `now` names the day too,
 *  and the year when it differs. A token that is no real date stays as is. */
export function localTimes(text: string, now: number = Date.now()): string {
  return text.replace(MOMENT, (token, instant: string) => {
    const at = new Date(instant);
    if (Number.isNaN(at.getTime())) return token;
    return wordedMoment(at, new Date(now));
  });
}

function wordedMoment(at: Date, now: Date): string {
  const time = at.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
  if (sameLocalDay(at, now)) return time;
  const day = at.toLocaleDateString(undefined, {
    weekday: "short",
    month: "short",
    day: "numeric",
    ...(at.getFullYear() === now.getFullYear() ? {} : { year: "numeric" }),
  });
  return `${time} on ${day}`;
}

function sameLocalDay(a: Date, b: Date): boolean {
  return a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate();
}

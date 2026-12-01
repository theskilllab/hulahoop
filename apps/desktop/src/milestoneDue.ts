/** When a milestone is due, shared by the Milestones screen and the menu bar status. */

const DAY = 864e5;

/** A milestone's target date as local midnight, or null when it has none or it does not parse. */
export function parseDate(iso: string | null): Date | null {
  if (!iso) return null;
  const date = new Date(`${iso.slice(0, 10)}T00:00:00`);
  return Number.isNaN(date.getTime()) ? null : date;
}

/** Whole days from `today` to the target date: negative when overdue, null without a date. */
export function daysUntilDue(targetDate: string | null, today: Date): number | null {
  const due = parseDate(targetDate);
  if (!due) return null;
  const start = new Date(today);
  start.setHours(0, 0, 0, 0);
  return Math.round((due.getTime() - start.getTime()) / DAY);
}

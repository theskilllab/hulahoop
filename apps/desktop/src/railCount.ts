/** The sidebar's counts as text: the folded badge's label and a row's accessible name. */

/** The folded badge has room for two digits; past that it says "99+". */
const BADGE_CAP = 99;

/** What a folded sidebar's badge reads for `count`. */
export function badgeText(count: number): string {
  return count > BADGE_CAP ? `${BADGE_CAP}+` : String(count);
}

/** A nav row's accessible name with its count ("Inbox, 3"), or undefined to keep the plain label. */
export function navName(label: string, count?: number): string | undefined {
  return count && count > 0 ? `${label}, ${count}` : undefined;
}

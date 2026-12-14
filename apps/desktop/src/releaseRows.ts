import type { ReleaseRow } from "./releaseApi";

/** The releases of one version, one row per repository. */
export interface VersionGroup {
  version: string;
  rows: ReleaseRow[];
}

const newest = (rows: ReleaseRow[]) => rows.reduce((latest, row) => (row.date > latest ? row.date : latest), "");

/**
 * A milestone's releases with the same version together: the group with the
 * newest release first, and the rows of a group by repository name.
 */
export function groupByVersion(rows: ReleaseRow[]): VersionGroup[] {
  const byVersion = new Map<string, ReleaseRow[]>();
  for (const row of rows) byVersion.set(row.version, [...(byVersion.get(row.version) ?? []), row]);
  return [...byVersion]
    .map(([version, group]) => ({ version, rows: [...group].sort((a, b) => a.repoName.localeCompare(b.repoName)) }))
    .sort((a, b) => newest(b.rows).localeCompare(newest(a.rows)));
}

import type { IssueSummary } from "./api";
import type { Column } from "./components/TaskBoard";

/** One status pill of the phone's task list; `status` null is Active, every task shown. */
export interface StatusPill {
  status: string | null;
  label: string;
  count: number;
}

/** Active first, then one pill per board column with how many shown tasks it holds, in the board's order. */
export function statusPills(shown: IssueSummary[], columns: Column[]): StatusPill[] {
  return [
    { status: null, label: "Active", count: shown.length },
    ...columns.map((column) => ({
      status: column.status,
      label: column.title,
      count: shown.filter((issue) => issue.status === column.status).length,
    })),
  ];
}

/** The shown tasks a status pill keeps: all of them for Active. */
export function applyStatusFilter(shown: IssueSummary[], status: string | null): IssueSummary[] {
  return status === null ? shown : shown.filter((issue) => issue.status === status);
}

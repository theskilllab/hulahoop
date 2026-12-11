import type { InboxFilter as Filter } from "../inbox";
import Seg from "./Seg";
import "./InboxFilter.css";

/**
 * Above the Inbox's list while anything is proposed: everything, or only the
 * proposed tasks; under the latter, a box that checks every one of them.
 */
export default function InboxFilter({
  filter,
  onFilter,
  total,
  proposed,
  allChecked,
  onCheckAll,
}: {
  filter: Filter;
  onFilter: (filter: Filter) => void;
  /** Every row under "All". */
  total: number;
  proposed: number;
  allChecked: boolean;
  onCheckAll: (on: boolean) => void;
}) {
  return (
    <div className="inbox-filter">
      <Seg
        small
        label="Show"
        value={filter}
        onChange={onFilter}
        options={[
          { value: "all", label: `All · ${total}` },
          { value: "proposed", label: `Proposed · ${proposed}` },
        ]}
      />
      {filter === "proposed" ? (
        <label className="inbox-filter-all">
          <input type="checkbox" checked={allChecked} onChange={(event) => onCheckAll(event.target.checked)} />
          Select all
        </label>
      ) : null}
    </div>
  );
}

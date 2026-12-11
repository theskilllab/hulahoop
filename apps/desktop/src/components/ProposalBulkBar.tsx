import { useState } from "react";
import Select from "./Select";
import { priorityChoices } from "./TaskBits";
import "./ProposalBulkBar.css";

/** What to do with every checked proposal at once. */
export default function ProposalBulkBar({
  count,
  busy,
  onAccept,
  onDismiss,
  onClear,
}: {
  count: number;
  /** A decision is on its way; nothing more can be sent until it lands. */
  busy: boolean;
  onAccept: (priority: string) => void;
  onDismiss: () => void;
  onClear: () => void;
}) {
  const [priority, setPriority] = useState("medium");
  return (
    <div className="proposal-bulk" role="toolbar" aria-label="Checked proposals">
      <span className="proposal-bulk-count">{count} selected</span>
      <Select label="Priority" value={priority} options={priorityChoices} onChange={setPriority} disabled={busy} />
      <button type="button" className="primary" disabled={busy} onClick={() => onAccept(priority)}>
        Accept {count}
      </button>
      <button type="button" className="btn" disabled={busy} onClick={onDismiss}>
        Dismiss {count}
      </button>
      <button type="button" className="ghost" disabled={busy} onClick={onClear}>
        Clear
      </button>
    </div>
  );
}

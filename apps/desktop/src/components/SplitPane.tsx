import type { ReactNode } from "react";
import "./SplitPane.css";

/** A list on the left beside the item being read on the right; stacked on narrow windows. */
export default function SplitPane({ list, detail, label }: { list: ReactNode; detail: ReactNode; label: string }) {
  return (
    <div className="split-pane">
      <div className="split-pane-list" role="region" aria-label={label}>
        {list}
      </div>
      <div className="split-pane-detail">{detail}</div>
    </div>
  );
}

import type { ReactNode } from "react";
import "./FilterPill.css";

interface Props {
  pressed: boolean;
  onClick: () => void;
  icon?: ReactNode;
  /** How many items the pill stands for, drawn after its label. */
  count?: number;
  className?: string;
  /** Set when the pill opens a sheet rather than filtering at once. */
  opensDialog?: boolean;
  children: ReactNode;
}

/** The phone's filter pill, as the mobile prototype's `.fpill`: on when pressed, with an optional count. */
export default function FilterPill({ pressed, onClick, icon, count, className, opensDialog, children }: Props) {
  return (
    <button
      type="button"
      className={className ? `fpill ${className}` : "fpill"}
      aria-pressed={pressed}
      aria-haspopup={opensDialog ? "dialog" : undefined}
      onClick={onClick}
    >
      {icon}
      {children}
      {count === undefined ? null : <span className="fpill-n">{count}</span>}
    </button>
  );
}

/** One row of filter pills that scrolls sideways when they do not fit. */
export function FilterPillRow({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="fpill-row" role="group" aria-label={label}>
      {children}
    </div>
  );
}

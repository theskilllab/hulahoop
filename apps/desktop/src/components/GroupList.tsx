import type { ReactNode } from "react";
import "./GroupList.css";

/** A titled group of rows, as on the phone's Settings: a small header, then rows from edge to edge. */
export function Group({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="group">
      <h3 className="group-title">{title}</h3>
      {children}
    </section>
  );
}

/**
 * One row of a group: an optional lead, the title over an optional sub-line,
 * and an optional trail. It is a button only when it acts, so a row that holds
 * its own control (a switch, Sign out) does not nest one button in another.
 */
export function GroupRow({ title, sub, lead, trail, onClick, role, checked }: {
  title: ReactNode;
  sub?: ReactNode;
  lead?: ReactNode;
  trail?: ReactNode;
  onClick?: () => void;
  role?: "radio";
  checked?: boolean;
}) {
  const content = (
    <>
      {lead ? <span className="group-row-lead">{lead}</span> : null}
      <span className="group-row-text">
        {title}
        {sub ? <span className="group-row-sub">{sub}</span> : null}
      </span>
      {trail ? <span className="group-row-trail">{trail}</span> : null}
    </>
  );
  const ariaChecked = role ? Boolean(checked) : undefined;
  if (onClick) {
    return (
      <button type="button" className="group-row" role={role} aria-checked={ariaChecked} onClick={onClick}>
        {content}
      </button>
    );
  }
  return <div className="group-row" role={role} aria-checked={ariaChecked}>{content}</div>;
}

/** A padded line of muted text inside or after a group: an empty state, an error or a closing note. */
export function GroupNote({ children, role }: { children: ReactNode; role?: "alert" }) {
  return <p className={role === "alert" ? "group-note error" : "group-note"} role={role}>{children}</p>;
}

import { useEffect, useRef, type ReactNode } from "react";
import Icon from "../Icon";
import "./DetailPane.css";

// Each of these owns Escape while it is on the page.
const ESCAPE_OWNERS = "dialog[open], .ctx-menu, .palette, .sel-scrim";
const FIELDS = "input, textarea, select, [contenteditable='true']";

/** Calls `onClose` on an Escape that nothing else on the page should take, while `active`. */
function useEscapeToClose(active: boolean, onClose: () => void) {
  const latest = useRef(onClose);
  latest.current = onClose;
  useEffect(() => {
    if (!active) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented) return;
      if (document.querySelector(ESCAPE_OWNERS)) return;
      if (event.target instanceof Element && event.target.closest(FIELDS)) return;
      latest.current();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [active]);
}

/**
 * The detail beside a list. Where it can close (a tablet) it gets a bar with
 * a close button and its title, and Escape closes it; elsewhere it is only its
 * children, so the Mac and the phone draw exactly what they did.
 */
export default function DetailPane({
  closable,
  title,
  label,
  onClose,
  children,
}: {
  closable: boolean;
  title: string;
  /** The close button's accessible name, e.g. "Close Inbox detail". */
  label: string;
  onClose: () => void;
  children: ReactNode;
}) {
  useEscapeToClose(closable, onClose);
  if (!closable) return <>{children}</>;
  return (
    <div className="detail-pane">
      <header className="detail-pane-bar">
        <button type="button" className="icon-btn detail-pane-close" aria-label={label} onClick={onClose}>
          <Icon name="close" />
        </button>
        <span className="detail-pane-title">{title}</span>
      </header>
      {children}
    </div>
  );
}

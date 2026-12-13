import type { LumiMessage } from "../api";
import Icon from "../Icon";
import { RoutineTag } from "./LumiReport";
import "./LumiPill.css";

const reports = (count: number) => (count === 1 ? "1 unread report" : `${count} unread reports`);

/**
 * Lumi's pill with the panel closed. With unread reports it counts them in a
 * badge and a notice above it names the newest; either one opens the panel.
 */
export default function LumiPill({ unread, onOpen }: { unread: LumiMessage[]; onOpen: () => void }) {
  const newest = unread[unread.length - 1];
  const title = newest ? (newest.title ?? "Routine report") : null;
  return (
    <>
      {title !== null ? (
        <button type="button" className="as-peek" aria-label={`Open Lumi: ${title}`} onClick={onOpen}>
          <RoutineTag />
          <span className="truncate">{title}</span>
        </button>
      ) : null}
      <button
        className="as-pill"
        onClick={onOpen}
        aria-expanded={false}
        aria-label={unread.length > 0 ? `Open Lumi, ${reports(unread.length)}` : "Open Lumi"}
      >
        <span className="as-ic">
          <Icon name="spark" size={18} />
        </span>
        <span>Ask Lumi</span>
        {unread.length > 0 ? (
          <span className="as-badge" aria-label={`${reports(unread.length)} in Lumi`}>
            {unread.length}
          </span>
        ) : (
          <kbd>⌘J</kbd>
        )}
      </button>
    </>
  );
}

import { useState, type ReactNode } from "react";
import { MarkdownView } from "./prose";
import "./LumiReport.css";

/** The tag that marks what a routine sent. */
export function RoutineTag() {
  return <span className="chip info">routine</span>;
}

/**
 * A routine's report: Lumi speaking first. The body is clamped until Full
 * report opens it in place; Show less clamps it again and leaves the panel's
 * width alone, since the person may have chosen it by hand.
 */
export default function LumiReport({
  title,
  body,
  onExpand,
  children,
}: {
  title: string | null;
  body: string;
  /** Full report was pressed: the panel goes wide. */
  onExpand: () => void;
  /** The action list, the cards and the sources, drawn between the body and the button. */
  children?: ReactNode;
}) {
  const [full, setFull] = useState(false);
  return (
    <>
      <div className="as-from">
        <RoutineTag />
        <strong>{title ?? "Routine report"}</strong>
      </div>
      <MarkdownView className={full ? "as-md" : "as-md as-clamp"} value={body} mentions={[]} />
      {children}
      <button
        type="button"
        className="linkbtn"
        aria-expanded={full}
        onClick={() => {
          if (full) {
            setFull(false);
            return;
          }
          setFull(true);
          onExpand();
        }}
      >
        {full ? "Show less" : "Full report"}
      </button>
    </>
  );
}

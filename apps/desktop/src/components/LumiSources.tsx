import type { LumiSource } from "../api";
import "./LumiSources.css";

/** The tasks an answer was read from, as links that open them. */
export default function LumiSources({
  sources,
  onOpen,
}: {
  sources: LumiSource[];
  onOpen: (issueId: string) => void;
}) {
  if (sources.length === 0) return null;
  return (
    <div className="as-src">
      <span>Sources:</span>
      {sources.map((source) => (
        <button
          key={source.issueId}
          type="button"
          className="linkbtn"
          title={source.title}
          onClick={() => onOpen(source.issueId)}
        >
          {source.key}
        </button>
      ))}
    </div>
  );
}

/** What Lumi is doing while an answer is owed. */
export function LumiReading({ task }: { task: LumiSource | null }) {
  return (
    <div className="as-read" role="status">
      <span className="as-spin" aria-hidden="true" />
      {task ? `Reading ${task.key}…` : "Thinking…"}
    </div>
  );
}

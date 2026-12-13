import type { LumiArtifactSource, LumiSource } from "../api";
import "./LumiSources.css";

/** The tasks and artifacts an answer was read from, as links that open them: tasks first. */
export default function LumiSources({
  sources,
  artifacts,
  onOpen,
  onOpenArtifact,
}: {
  sources: LumiSource[];
  artifacts: LumiArtifactSource[];
  onOpen: (issueId: string) => void;
  onOpenArtifact: (artifactId: string) => void;
}) {
  if (sources.length === 0 && artifacts.length === 0) return null;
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
      {artifacts.map((artifact) => (
        <button
          key={artifact.artifactId}
          type="button"
          className="linkbtn"
          title={artifact.attachedTo || undefined}
          onClick={() => onOpenArtifact(artifact.artifactId)}
        >
          {artifact.title}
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

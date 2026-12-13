import type { LumiMessage } from "../api";
import Icon from "../Icon";
import LumiActions from "./LumiActions";
import LumiChips from "./LumiChips";
import LumiReport from "./LumiReport";
import LumiRoutineCard from "./LumiRoutineCard";
import LumiSources from "./LumiSources";
import { MarkdownView } from "./prose";

/**
 * One of Lumi's messages: an answer, or a routine's report. Under the words
 * come what Lumi did, a card per routine it created, and what it read.
 */
export default function LumiReply({
  message,
  chips,
  onOpenIssue,
  onOpenArtifact,
  onOpenRoutine,
  onUndone,
  onExpand,
  onPick,
}: {
  message: LumiMessage;
  /** The quick replies to draw under this message; empty for all but the last reply. */
  chips: string[];
  onOpenIssue: (id: string) => void;
  onOpenArtifact: (id: string) => void;
  onOpenRoutine: (id: string) => void;
  onUndone: () => void;
  /** A report asked to be read whole: the panel goes wide. */
  onExpand: () => void;
  onPick: (chip: string) => void;
}) {
  const details = (
    <>
      <LumiActions actions={message.actions} skipped={message.skipped} onOpen={onOpenIssue} onUndone={onUndone} />
      {message.createdRoutines.map((routine) => (
        <LumiRoutineCard key={routine.id} routine={routine} onOpenRoutine={onOpenRoutine} />
      ))}
      <LumiSources
        sources={message.sources}
        artifacts={message.artifactSources}
        onOpen={onOpenIssue}
        onOpenArtifact={onOpenArtifact}
      />
    </>
  );
  return (
    <div className="as-m bot" data-message-id={message.id}>
      <span className="av bot">
        <Icon name="spark" size={14} />
      </span>
      <div className="as-c">
        {message.routineId ? (
          <LumiReport title={message.title} body={message.body} onExpand={onExpand}>
            {details}
          </LumiReport>
        ) : (
          <>
            <MarkdownView className="as-md" value={message.body} mentions={[]} />
            {details}
            {chips.length > 0 ? <LumiChips chips={chips} onPick={onPick} /> : null}
          </>
        )}
      </div>
    </div>
  );
}

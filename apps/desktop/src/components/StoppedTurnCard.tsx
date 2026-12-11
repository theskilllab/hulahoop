import { useState } from "react";
import type { Comment } from "../api";
import { answerStoppedTurn, passTurn, type StoppedTurn } from "../turnApi";
import { MarkdownView } from "./prose";
import { QaHead } from "./QuestionAnswer";

/**
 * A turn recorded as done that the decision model read otherwise, as the
 * server's pinned note: who read it, as what and how surely. The person
 * sends the stopped agent an answer, which gives it another turn, or
 * continues to the agent the workflow names next. There is no resume
 * without an answer: it would give the same agent nothing to act on.
 */
export default function StoppedTurnCard({ issueId, note, stopped, onChanged, onError }: {
  issueId: string;
  note: Comment;
  stopped: StoppedTurn;
  onChanged: () => void | Promise<void>;
  onError: (message: string) => void;
}) {
  const [busy, setBusy] = useState(false);
  const [answer, setAnswer] = useState("");
  const typed = answer.trim() !== "";
  const proceed = stopped.nextAgent ? `Continue to ${stopped.nextAgent}` : "Continue";

  async function send(decide: () => Promise<void>) {
    setBusy(true);
    try {
      await decide();
      await onChanged();
    } catch (cause) {
      onError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="blocked-q qa qa-reason" role="region" aria-label="Why the task is blocked">
      <QaHead kind="reason" author={note.author} state="open" />
      <p>
        <strong>{`${stopped.reader} read this turn as ${stopped.read} (${stopped.probability.toFixed(2)})`}</strong>
      </p>
      <MarkdownView className="cm-body" value={note.body} />
      <textarea
        rows={3}
        value={answer}
        aria-label="Your answer"
        placeholder={`Type an answer to send this back to ${stopped.agent}. Leave it empty to continue.`}
        onChange={(event) => setAnswer(event.target.value)}
      />
      <div className="row end">
        <button type="button" className={typed ? "secondary" : "primary"} disabled={busy} onClick={() => void send(() => passTurn(issueId))}>
          {proceed}
        </button>
        <button
          type="button"
          className={typed ? "primary" : "secondary"}
          disabled={busy || !typed}
          onClick={() => void send(() => answerStoppedTurn(issueId, answer.trim()))}
        >
          {`Send answer to ${stopped.agent}`}
        </button>
      </div>
    </div>
  );
}

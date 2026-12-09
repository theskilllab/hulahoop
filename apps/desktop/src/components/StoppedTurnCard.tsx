import { useState } from "react";
import type { Comment } from "../api";
import { answerStoppedTurn, passTurn, type StoppedTurn } from "../turnApi";
import { MarkdownView } from "./prose";
import { QaHead } from "./QuestionAnswer";

/**
 * A turn recorded as done that the decision model read otherwise, as the
 * server's pinned note: who read it, as what and how surely. The person
 * gives the agent another turn, with an answer if they want, or says the
 * turn was finished and the task goes on.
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
        placeholder={`Answer, and ${stopped.agent} takes another turn with it.`}
        onChange={(event) => setAnswer(event.target.value)}
      />
      <div className="row end">
        <button type="button" className="secondary" disabled={busy} onClick={() => void send(() => passTurn(issueId))}>
          The turn was finished
        </button>
        <button type="button" className="primary" disabled={busy} onClick={() => void send(() => answerStoppedTurn(issueId, answer.trim()))}>
          {answer.trim() ? "Answer and resume" : "Resume"}
        </button>
      </div>
    </div>
  );
}

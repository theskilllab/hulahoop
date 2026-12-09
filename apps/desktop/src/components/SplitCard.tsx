import { useState } from "react";
import type { Comment } from "../api";
import { acceptSplit, answerSplit, rejectSplit, type ProposedSubTask, type SplitProposal } from "../splitApi";
import { MarkdownView } from "./prose";
import { QaHead } from "./QuestionAnswer";
import "./SplitCard.css";

const ASKED_AGAIN = "Your last answer did not say whether to split. Choose below, or say it another way.";

/** `Keeps: EX-4. Replaces: EX-5 (not started).`, or null when the split touches no sub-task. */
function standingLine(proposal: SplitProposal): string | null {
  if (proposal.keeps.length === 0 && proposal.replaces.length === 0) return null;
  const keeps = proposal.keeps.length ? proposal.keeps.join(", ") : "nothing";
  const replaces = proposal.replaces.length ? `${proposal.replaces.join(", ")} (not started)` : "nothing";
  return `Keeps: ${keeps}. Replaces: ${replaces}.`;
}

function SubTaskItem({ sub }: { sub: ProposedSubTask }) {
  return (
    <li>
      <div className="split-sub-head">
        <strong>{sub.title}</strong>
        {sub.repository ? <span className="chip">{sub.repository}</span> : null}
        {sub.after.length ? <span className="dim">after {sub.after.join(", ")}</span> : null}
      </div>
      <details>
        <summary>Plan</summary>
        <MarkdownView className="cm-body" value={sub.plan} />
      </details>
    </li>
  );
}

/**
 * A proposed split as the agent's pinned question: the sub-tasks in order,
 * why, and Accept split and Reject. When a decision model reads typed answers,
 * the person can also answer in their own words.
 */
export default function SplitCard({ issueId, question, proposal, onChanged, onError }: {
  issueId: string;
  question: Comment;
  proposal: SplitProposal;
  onChanged: () => void | Promise<void>;
  onError: (message: string) => void;
}) {
  const [busy, setBusy] = useState(false);
  const [rejecting, setRejecting] = useState(false);
  const [reason, setReason] = useState("");
  const [answer, setAnswer] = useState("");
  const [askedAgain, setAskedAgain] = useState(proposal.askedAgain);
  const standing = standingLine(proposal);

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
  const accept = () => send(() => acceptSplit(issueId));
  const reject = () => send(() => rejectSplit(issueId, reason.trim() || null));
  const answerInWords = () =>
    send(async () => {
      const status = await answerSplit(issueId, answer.trim());
      setAnswer("");
      if (status === "blocked") setAskedAgain(true);
    });

  return (
    <div className="blocked-q qa qa-question split-card" role="region" aria-label="Question from the agent">
      <QaHead kind="question" author={question.author} state="open" />
      <p>I propose splitting this task into {proposal.subTasks.length} sub-tasks, started in this order:</p>
      <ol className="split-subs">
        {proposal.subTasks.map((sub) => (
          <SubTaskItem key={sub.position} sub={sub} />
        ))}
      </ol>
      <p>
        <strong>Why:</strong> {proposal.reason}
      </p>
      {standing ? <p className="dim">{standing}</p> : null}
      {askedAgain ? <p className="split-asked">{ASKED_AGAIN}</p> : null}
      {rejecting ? (
        <div className="split-reject">
          <textarea rows={2} value={reason} aria-label="What should be different? (optional)" onChange={(event) => setReason(event.target.value)} />
          <div className="row end">
            <button type="button" className="secondary" disabled={busy} onClick={() => setRejecting(false)}>
              Cancel
            </button>
            <button type="button" className="primary" disabled={busy} onClick={() => void reject()}>
              Reject split
            </button>
          </div>
        </div>
      ) : (
        <div className="row end">
          <button type="button" className="secondary" disabled={busy} onClick={() => setRejecting(true)}>
            Reject
          </button>
          <button type="button" className="primary" disabled={busy} onClick={() => void accept()}>
            Accept split
          </button>
        </div>
      )}
      {proposal.readsAnswers ? (
        <div className="split-words">
          <textarea rows={2} value={answer} aria-label="Or answer in your own words" onChange={(event) => setAnswer(event.target.value)} />
          <div className="row end">
            <button type="button" className="secondary" disabled={busy || !answer.trim()} onClick={() => void answerInWords()}>
              Answer
            </button>
          </div>
        </div>
      ) : null}
    </div>
  );
}

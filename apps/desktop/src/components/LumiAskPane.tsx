import { useState } from "react";
import type { InboxItem } from "../inbox";
import { answerLumiQuestion } from "../lumiApi";
import { MarkdownView } from "./prose";
import "./LumiAskPane.css";

/**
 * Lumi's question on a task, answered in place. The answer becomes the
 * person's comment on the task, which is where Lumi reads it.
 */
export default function LumiAskPane({
  item,
  onOpenTask,
  onChanged,
  onError,
}: {
  item: InboxItem;
  onOpenTask: (id: string) => void;
  onChanged: () => void | Promise<void>;
  onError: (message: string) => void;
}) {
  const { issue } = item;
  const [answer, setAnswer] = useState("");
  const [empty, setEmpty] = useState(false);
  const [busy, setBusy] = useState(false);

  async function send() {
    const text = answer.trim();
    setEmpty(!text);
    if (!text) return;
    setBusy(true);
    try {
      await answerLumiQuestion(issue.id, text);
      await onChanged();
    } catch (cause) {
      onError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="lumi-ask">
      <div className="lumi-ask-head">
        <span className="chip mono">{issue.key}</span>
        <button type="button" className="link" onClick={() => onOpenTask(issue.id)}>
          Open task {issue.key} →
        </button>
      </div>
      <h2>Lumi asks · {issue.key}</h2>
      <p className="muted">{issue.title}</p>
      <div className="lumi-ask-question" role="region" aria-label="Question from Lumi">
        <MarkdownView className="cm-body" value={issue.lumiQuestion?.body ?? ""} />
      </div>
      <div className="lumi-ask-form">
        <textarea
          rows={3}
          value={answer}
          aria-label="Your answer"
          placeholder="Your answer is added to the task as your comment."
          onChange={(event) => setAnswer(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
              event.preventDefault();
              void send();
            }
          }}
        />
        {empty ? (
          <p className="error" role="alert">
            Write an answer first.
          </p>
        ) : null}
        <div className="row end">
          <button type="button" className="primary" disabled={busy} onClick={() => void send()}>
            Answer
          </button>
        </div>
      </div>
    </div>
  );
}

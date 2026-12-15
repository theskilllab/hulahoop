import { useState } from "react";
import type { NotesWriting } from "../releaseApi";
import "./ReleaseNotesLine.css";

interface Props {
  writing: NotesWriting;
  /** The person has written in the notes, so nothing replaces them unasked. */
  touched: boolean;
  /** Write the untouched notes again. */
  onAgain: () => void;
  /** Drop the person's notes and write them again. */
  onReplace: () => void;
}

const tasks = (count: number) => `${count} ${count === 1 ? "task" : "tasks"}`;

/** The line under the release notes saying where the written notes stand. */
export default function ReleaseNotesLine({ writing, touched, onAgain, onReplace }: Props) {
  const [confirming, setConfirming] = useState(false);
  if (writing.state === "none") return null;
  if (writing.state === "writing") {
    return <p className="rel-notes-line">{touched ? "Notes were being written. Yours are kept." : "Writing the notes…"}</p>;
  }
  if (touched && confirming) {
    return (
      <p className="rel-notes-line">
        <span>This replaces your edits.</span>
        <button
          type="button"
          className="link"
          onClick={() => {
            setConfirming(false);
            onReplace();
          }}
        >
          Replace
        </button>
        <button type="button" className="link" onClick={() => setConfirming(false)}>
          Keep mine
        </button>
      </p>
    );
  }
  if (touched) {
    return (
      <p className="rel-notes-line">
        <button type="button" className="link" onClick={() => setConfirming(true)}>
          Write the notes again
        </button>
      </p>
    );
  }
  const ready = writing.state === "ready";
  return (
    <p className="rel-notes-line">
      <span>{ready ? `Written from ${tasks(writing.taskCount)}.` : `The notes could not be written: ${writing.reason ?? "no reason given"}.`}</span>
      <button type="button" className="link" onClick={onAgain}>
        {ready ? "Write again" : "Try again"}
      </button>
    </p>
  );
}

import { useCallback, useEffect, useRef, useState } from "react";
import "./Toast.css";

/** How long a toast that can be undone stays: long enough to read it and reach the button. */
const UNDO_MS = 5000;

type Message = { text: string; bad: boolean; undo?: () => void };

/**
 * One transient line at the bottom of the work area: "Saved", "BAL-4 → In review",
 * or the server's reason for refusing a move. Returns the node to render and a
 * function to show a message. A message given an `undo` carries an Undo button
 * instead of asking for confirmation first.
 */
export function useToast(duration = 2600) {
  const [message, setMessage] = useState<Message | null>(null);
  const timer = useRef<number | undefined>(undefined);

  const show = useCallback(
    (text: string, bad = false, undo?: () => void) => {
      window.clearTimeout(timer.current);
      setMessage({ text, bad, undo });
      const stay = undo ? UNDO_MS : bad ? duration * 2 : duration;
      timer.current = window.setTimeout(() => setMessage(null), stay);
    },
    [duration],
  );

  useEffect(() => () => window.clearTimeout(timer.current), []);

  const undo = () => {
    window.clearTimeout(timer.current);
    setMessage(null);
    message?.undo?.();
  };

  const node = message ? (
    <div className={message.bad ? "toast bad" : "toast"} role={message.bad ? "alert" : "status"}>
      {message.text}
      {message.undo ? (
        <button type="button" className="toast-undo" onClick={undo}>
          Undo
        </button>
      ) : null}
    </div>
  ) : null;

  return [node, show] as const;
}

import { useState } from "react";
import { type Issue, setIssueReady } from "../api";
import { errorText } from "../subTaskPanel";
import Seg from "./Seg";
import "./ReadyMarker.css";

type Planning = "unplanned" | "ready";

const OPTIONS: { value: Planning; label: string }[] = [
  { value: "unplanned", label: "Unplanned" },
  { value: "ready", label: "Ready" },
];

interface Props {
  issue: Pick<Issue, "id" | "status" | "ready">;
  onChanged: () => void | Promise<void>;
  onError: (message: string) => void;
}

/**
 * Lets a person mark a task in Backlog Unplanned or Ready, in the task panel.
 * Renders nothing for a task in any other status, since only Backlog has the marker.
 */
export default function ReadyMarker({ issue, onChanged, onError }: Props) {
  // The chosen state while it is being saved, so the plate moves at the click.
  const [pending, setPending] = useState<Planning | null>(null);
  if (issue.status !== "backlog") return null;
  const shown: Planning = pending ?? (issue.ready ? "ready" : "unplanned");

  async function choose(value: Planning) {
    if (pending !== null || value === shown) return;
    setPending(value);
    try {
      await setIssueReady(issue.id, value === "ready");
      await onChanged();
    } catch (cause) {
      onError(errorText(cause));
    } finally {
      setPending(null);
    }
  }

  return (
    <span className="ready-marker">
      <Seg small label="Planning" value={shown} options={OPTIONS} onChange={(value) => void choose(value)} />
    </span>
  );
}

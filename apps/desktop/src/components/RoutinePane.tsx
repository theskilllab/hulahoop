import { useState } from "react";
import Icon from "../Icon";
import type { Routine } from "../routineApi";
import { firingText, nextRunText } from "../routineWhen";
import RoutineHistory from "./RoutineHistory";
import { RoutineState } from "./RoutineList";
import "./Routines.css";

/** What a person can do to the routine open in the pane. */
export interface RoutineActions {
  onStop: () => void;
  onStart: () => void;
  onRunNow: () => void;
  onDelete: () => void;
  onOpenReport: (messageId: string) => void;
}

/** The right half of the Routines screen. It never shows a report: a sent run opens it in Lumi's panel. */
export default function RoutinePane({
  routine,
  now,
  busy,
  actions,
}: {
  routine: Routine;
  now: Date;
  busy: boolean;
  actions: RoutineActions;
}) {
  const [confirming, setConfirming] = useState(false);
  const last = routine.runs[0];

  return (
    <div className="skills-pane">
      <div className="row spread">
        <h2 className="truncate">{routine.name}</h2>
        <div className="row">
          <button className="secondary" disabled={busy} onClick={routine.active ? actions.onStop : actions.onStart}>
            {routine.active ? "Stop" : "Start"}
          </button>
          <button className="primary" disabled={busy} onClick={actions.onRunNow}>
            <Icon name="play" size={13} />
            Run now
          </button>
        </div>
      </div>

      <div className="row rt-chips">
        <RoutineState active={routine.active} />
        <span className="chip">
          <Icon name="clock" size={11} />
          {routine.schedule}
        </span>
        <span className="chip">Sent to Lumi</span>
      </div>

      <div className="rt-when">
        <div>
          <span className="field-label">Last run</span>
          <span>{last ? firingText(last, routine.timeZone, now) : "Not run yet"}</span>
        </div>
        <div>
          <span className="field-label">Next run</span>
          <span>{nextRunText(routine, now)}</span>
        </div>
        <p className="rt-sub">Times are in {routine.timeZone}</p>
      </div>

      <div className="field">
        <span className="field-label">Prompt</span>
        <p className="rt-prompt">{routine.prompt}</p>
      </div>

      <div className="field">
        <span className="field-label">Run history</span>
        <RoutineHistory runs={routine.runs} zone={routine.timeZone} now={now} onOpenReport={actions.onOpenReport} />
      </div>

      {confirming ? (
        <div className="review-bar" role="group" aria-label="Delete the routine">
          <span className="od-fill">{`Delete "${routine.name}"? Its past reports stay in Lumi's panel.`}</span>
          <button className="danger" disabled={busy} onClick={actions.onDelete}>
            Delete
          </button>
          <button className="ghost" onClick={() => setConfirming(false)}>
            Keep
          </button>
        </div>
      ) : (
        <div className="row">
          <button className="ghost" disabled={busy} onClick={() => setConfirming(true)}>
            Delete routine
          </button>
        </div>
      )}
    </div>
  );
}

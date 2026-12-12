import type { Routine } from "../routineApi";
import { nextRunText } from "../routineWhen";
import "./Routines.css";

/** A chip saying whether the routine runs on its schedule. */
export function RoutineState({ active }: { active: boolean }) {
  return <span className={active ? "chip ok" : "chip dashed"}>{active ? "Active" : "Stopped"}</span>;
}

/** The left half of the Routines screen: one card per routine the filter lets through. */
export default function RoutineList({
  routines,
  selectedId,
  onSelect,
  now,
}: {
  routines: Routine[];
  selectedId: string | null;
  onSelect: (id: string) => void;
  now: Date;
}) {
  return (
    <div className="skills-roster">
      {routines.length === 0 ? <p className="dim small">No routines match this filter.</p> : null}
      {routines.map((routine) => (
        <button
          key={routine.id}
          type="button"
          className="acard"
          aria-selected={routine.id === selectedId}
          onClick={() => onSelect(routine.id)}
        >
          <span className="rt-card-head">
            <strong className="truncate">{routine.name}</strong>
            <RoutineState active={routine.active} />
          </span>
          <span className="rt-sub truncate">{routine.schedule}</span>
          <span className="rt-sub truncate">Next: {nextRunText(routine, now)}</span>
        </button>
      ))}
    </div>
  );
}

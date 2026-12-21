import { useEffect, useState } from "react";
import PageHeader from "../PageHeader";
import DetailPane from "../components/DetailPane";
import RoutineList from "../components/RoutineList";
import RoutinePane from "../components/RoutinePane";
import Seg from "../components/Seg";
import { plural } from "../components/TaskBits";
import { useDetailPane } from "../detailPane";
import { deleteRoutine, runRoutineNow, startRoutine, stopRoutine, type Routine } from "../routineApi";

type Filter = "all" | "active" | "stopped";

const FILTERS: { value: Filter; label: string }[] = [
  { value: "all", label: "All" },
  { value: "active", label: "Active" },
  { value: "stopped", label: "Stopped" },
];

function shown(routines: Routine[], filter: Filter): Routine[] {
  if (filter === "all") return routines;
  return routines.filter((routine) => routine.active === (filter === "active"));
}

function NoRoutines() {
  return (
    <div className="empty">
      <strong>No routines yet</strong>
      <span className="dim small">
        {
          'A routine is something Lumi does on a schedule and reports in its panel. Ask Lumi to set one up, for example "send me a recap of the day\'s progress every day".'
        }
      </span>
    </div>
  );
}

/**
 * The workspace's routines and the one open beside them. There is no form: a
 * routine is made by asking Lumi, and its reports are read in Lumi's panel.
 */
export default function Routines({
  routines,
  onChanged,
  onOpenReport,
  initialSelectedId = null,
}: {
  routines: Routine[];
  /** Loads the list again after a change. */
  onChanged: () => Promise<void>;
  onOpenReport: (messageId: string) => void;
  /** The routine to open first; an id not in the list opens the first routine shown. */
  initialSelectedId?: string | null;
}) {
  const [filter, setFilter] = useState<Filter>("all");
  const [selectedId, setSelectedId] = useState<string | null>(initialSelectedId);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const pane = useDetailPane("routines");
  const { show } = pane;
  // Arriving on a named routine (from Lumi) is asking to see it.
  useEffect(() => {
    if (initialSelectedId) show();
  }, [initialSelectedId, show]);
  const now = new Date();
  const visible = shown(routines, filter);
  // A routine the filter now hides stays open until another is picked.
  const selected = routines.find((routine) => routine.id === selectedId) ?? visible[0] ?? null;

  async function act(routine: Routine, action: () => Promise<string | null>) {
    // The routine acted on stays open, even when the change moves it out of the filter.
    setSelectedId(routine.id);
    setBusy(true);
    setError(null);
    try {
      setError(await action());
    } catch (cause) {
      setError(String(cause instanceof Error ? cause.message : cause));
    } finally {
      await onChanged();
      setBusy(false);
    }
  }

  function actionsOn(routine: Routine) {
    const quietly = (call: (id: string) => Promise<void>) => () =>
      void act(routine, async () => {
        await call(routine.id);
        return null;
      });
    return {
      onStop: quietly(stopRoutine),
      onStart: quietly(startRoutine),
      onRunNow: () =>
        void act(routine, async () => {
          const firing = await runRoutineNow(routine.id);
          return firing.status === "failed" ? (firing.reason ?? "The run could not start") : null;
        }),
      onDelete: quietly(async (id) => {
        await deleteRoutine(id);
        setSelectedId(null);
      }),
      onOpenReport,
    };
  }

  const active = routines.filter((routine) => routine.active).length;

  return (
    <section className="screen fill">
      <PageHeader
        title="Routines"
        subtitle={plural(active, "active routine")}
        actions={<Seg<Filter> label="Which routines to show" value={filter} onChange={setFilter} options={FILTERS} />}
      />

      {error ? (
        <p className="error" role="alert">
          {error}
        </p>
      ) : null}

      {routines.length === 0 ? (
        <NoRoutines />
      ) : (
        <div className={pane.open ? "skills-body" : "skills-body nodetail"}>
          <RoutineList
            routines={visible}
            selectedId={pane.open ? (selected?.id ?? null) : null}
            onSelect={(id) => {
              setSelectedId(id);
              show();
            }}
            now={now}
          />
          {pane.open && selected ? (
            <DetailPane closable={pane.closable} title="Routine" label="Close Routines detail" onClose={pane.close}>
              <RoutinePane key={selected.id} routine={selected} now={now} busy={busy} actions={actionsOn(selected)} />
            </DetailPane>
          ) : null}
        </div>
      )}
    </section>
  );
}

import Icon from "../Icon";
import type { RoutineFiring } from "../routineApi";
import { firingText } from "../routineWhen";
import "./Routines.css";

/** Each status as a glyph and a word, so it never rests on colour alone. */
const STATUS: Record<string, { word: string; icon: string; tone: string }> = {
  sent: { word: "Sent", icon: "check", tone: "chip ok" },
  failed: { word: "Failed", icon: "alert", tone: "chip bad" },
  skipped: { word: "Skipped", icon: "minus", tone: "chip dashed" },
  running: { word: "Running", icon: "refresh", tone: "chip info" },
};

function FiringLine({ firing, when }: { firing: RoutineFiring; when: string }) {
  const status = STATUS[firing.status] ?? { word: firing.status, icon: "question", tone: "chip" };
  return (
    <>
      <span className={status.tone}>
        <Icon name={status.icon} size={11} />
        {status.word}
      </span>
      <span className="rt-sub fill">{when}</span>
      {firing.trigger === "run_now" ? <span className="rt-sub">Run now</span> : null}
    </>
  );
}

/** A routine's firings, newest first; a sent one opens its report in Lumi's panel. */
export default function RoutineHistory({
  runs,
  zone,
  now,
  onOpenReport,
}: {
  runs: RoutineFiring[];
  zone: string;
  now: Date;
  onOpenReport: (messageId: string) => void;
}) {
  if (runs.length === 0) {
    return <p className="dim small">No runs yet. Press Run now and Lumi will post the first report.</p>;
  }
  return (
    <ul className="rt-history" aria-label="Run history">
      {runs.map((firing) => {
        const when = firingText(firing, zone, now);
        const report = firing.status === "sent" ? firing.messageId : null;
        return (
          <li key={firing.id}>
            {report ? (
              <button
                type="button"
                className="rt-run"
                aria-label={`Open the report of ${when} in Lumi`}
                onClick={() => onOpenReport(report)}
              >
                <FiringLine firing={firing} when={when} />
              </button>
            ) : (
              <div className="rt-run">
                <FiringLine firing={firing} when={when} />
              </div>
            )}
            {firing.reason && (firing.status === "failed" || firing.status === "skipped") ? (
              <p className="rt-reason">{firing.reason}</p>
            ) : null}
          </li>
        );
      })}
    </ul>
  );
}

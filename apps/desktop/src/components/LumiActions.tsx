import { useState, type ReactNode } from "react";
import type { LumiSource } from "../api";
import Icon from "../Icon";
import { undoLumiAction, type LumiAction, type LumiSkipped } from "../lumiApi";
import "./LumiActions.css";

type Open = (issueId: string) => void;

/**
 * What Lumi did while answering: one row per action and per thing it skipped.
 * Each row's state is an icon and a hidden word as well as a colour, so it
 * never rests on colour alone.
 */
export default function LumiActions({
  actions,
  skipped,
  onOpen,
  onUndone,
}: {
  actions: LumiAction[];
  skipped: LumiSkipped[];
  onOpen: Open;
  /** An Undo went through: the panel reloads and the board behind it too. */
  onUndone: () => void;
}) {
  // An undone row is kept here so it reads "Undone" before the reload lands.
  const [undone, setUndone] = useState<Record<string, LumiAction>>({});
  if (actions.length === 0 && skipped.length === 0) return null;

  const shown = actions.map((action) => undone[action.id] ?? action);
  const groups = [...new Set(shown.flatMap((action) => (action.group ? [action.group] : [])))];
  const row = (action: LumiAction) => (
    <ActionRow
      key={action.id}
      action={action}
      onOpen={onOpen}
      onUndone={(after) => {
        setUndone((was) => ({ ...was, [after.id]: after }));
        onUndone();
      }}
    />
  );

  return (
    <div className="as-acts">
      {shown.filter((action) => !action.group).map(row)}
      {groups.map((group) => (
        <div key={group} className="as-g">
          <div className="as-gh">{group}</div>
          {shown.filter((action) => action.group === group).map(row)}
        </div>
      ))}
      {skipped.map((entry, index) => (
        <Row key={`skip-${index}`} state="skip">
          {entry.task ? (
            <>
              <TaskLink task={entry.task} onOpen={onOpen} />
              <span className="sub">{entry.reason}</span>
            </>
          ) : (
            entry.reason
          )}
        </Row>
      ))}
    </div>
  );
}

function ActionRow({
  action,
  onOpen,
  onUndone,
}: {
  action: LumiAction;
  onOpen: Open;
  onUndone: (after: LumiAction) => void;
}) {
  const [busy, setBusy] = useState(false);
  const [refusal, setRefusal] = useState<string | null>(null);

  async function undo() {
    setBusy(true);
    setRefusal(null);
    try {
      onUndone(await undoLumiAction(action.id));
    } catch (cause) {
      setRefusal(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
    }
  }

  const end =
    action.undo === "available" ? (
      <button type="button" className="linkbtn" disabled={busy} onClick={() => void undo()}>
        Undo
      </button>
    ) : action.undo === "undone" ? (
      <span className="muted as-fine">Undone</span>
    ) : null;

  return (
    <Row state={action.state === "refused" ? "fail" : "done"} struck={action.undo === "undone"} end={end}>
      <Sentence text={action.text} task={action.task} onOpen={onOpen} />
      {action.state === "refused" && action.reason ? <span className="sub">{action.reason}</span> : null}
      {action.undo === "never" ? <span className="sub">This can&apos;t be undone.</span> : null}
      {refusal ? (
        <span className="sub" role="alert">
          {refusal}
        </span>
      ) : null}
    </Row>
  );
}

const WORD = { done: "Done", skip: "Skipped", fail: "Refused" } as const;

function Row({
  state,
  struck = false,
  end = null,
  children,
}: {
  state: keyof typeof WORD;
  struck?: boolean;
  end?: ReactNode;
  children: ReactNode;
}) {
  return (
    <div className={`as-act ${state}`}>
      <span className="gl">
        <span className="sr-only">{WORD[state]}: </span>
        {state === "done" ? <Icon name="check" size={12} /> : null}
        {state === "skip" ? <span aria-hidden="true">–</span> : null}
        {state === "fail" ? <Icon name="close" size={12} /> : null}
      </span>
      <span className={struck ? "tx undone" : "tx"}>{children}</span>
      <span>{end}</span>
    </div>
  );
}

/** The row's sentence, with the first mention of its task's key as a link that opens it. */
function Sentence({ text, task, onOpen }: { text: string; task: LumiSource | null; onOpen: Open }) {
  const at = task ? text.indexOf(task.key) : -1;
  if (!task || at < 0) return <>{text}</>;
  return (
    <>
      {text.slice(0, at)}
      <TaskLink task={task} onOpen={onOpen} />
      {text.slice(at + task.key.length)}
    </>
  );
}

function TaskLink({ task, onOpen }: { task: LumiSource; onOpen: Open }) {
  return (
    <button type="button" className="linkbtn" title={task.title} onClick={() => onOpen(task.issueId)}>
      {task.key}
    </button>
  );
}

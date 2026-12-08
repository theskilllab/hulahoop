import type { Issue, IssueStats } from "../api";
import { familyRan, shownStats, type RollMode, type TaskEffort } from "../effortRoll";
import "./EffortRoll.css";
import Seg from "./Seg";
import { StatusIcon, fmtTokens, fmtUsd, plural } from "./TaskBits";

/** The REL-104 strip: what this task has cost across every agent and run. */
export function EffortStats({ stats }: { stats: IssueStats }) {
  if (!stats.runs) return null;
  const perTurn = stats.turns ? (stats.toolCalls / stats.turns).toFixed(1) : null;
  return (
    <dl className="effort" aria-label="Effort on this task">
      <div>
        <dt>Runs</dt>
        <dd>
          {stats.runs}
          {stats.failedRuns ? <span className="bad"> · {stats.failedRuns} failed</span> : null}
        </dd>
      </div>
      <div>
        <dt>Turns</dt>
        <dd>{stats.turns}</dd>
      </div>
      <div>
        <dt>Tool calls</dt>
        <dd>
          {stats.toolCalls}
          {perTurn ? <span className="dim"> · {perTurn} per turn</span> : null}
        </dd>
      </div>
      <div>
        <dt>Tokens</dt>
        <dd>{fmtTokens(stats.tokens)}</dd>
      </div>
      <div>
        <dt>Cost</dt>
        <dd>
          {fmtUsd(stats.apiEquivalentUsd)} <span className="dim">at API rates</span>
        </dd>
      </div>
    </dl>
  );
}

const DASH = <span className="dim">–</span>;

/** A row's four figures; a task with no runs shows a dash in each. */
function Figures({ stats }: { stats: IssueStats }) {
  const ran = stats.runs > 0;
  return (
    <>
      <span className="roll-num">
        {ran ? stats.runs : DASH}
        {ran && stats.failedRuns ? <em className="roll-fail">{stats.failedRuns} failed</em> : null}
      </span>
      <span className="roll-num">{ran ? stats.turns : DASH}</span>
      <span className="roll-num">{ran ? fmtTokens(stats.tokens) : DASH}</span>
      <span className="roll-num">{ran ? fmtUsd(stats.apiEquivalentUsd) : DASH}</span>
    </>
  );
}

function RollRow({ row, own, onOpen }: { row: TaskEffort; own: boolean; onOpen: (id: string) => void }) {
  const { issue, stats } = row;
  const task = (
    <span className="roll-task">
      <StatusIcon status={issue.status} />
      <span className="mono dim roll-key">{issue.key}</span>
      <span className={own ? "roll-title dim" : "roll-title"}>{own ? "This task" : issue.title}</span>
    </span>
  );
  if (own) {
    return (
      <div className="roll-row">
        {task}
        <Figures stats={stats} />
      </div>
    );
  }
  return (
    <button
      type="button"
      className="roll-row"
      aria-label={`Open ${issue.key}, ${issue.title}: ${plural(stats.runs, "run")}, ${fmtUsd(stats.apiEquivalentUsd)}`}
      onClick={() => onOpen(issue.id)}
    >
      {task}
      <Figures stats={stats} />
    </button>
  );
}

/** How much each task took: the task's own row first, then its sub-tasks. */
function RollTable({ tasks, onOpen }: { tasks: TaskEffort[]; onOpen: (id: string) => void }) {
  return (
    <div className="roll" role="group" aria-label="Runs and cost by task">
      <div className="roll-row roll-head" aria-hidden="true">
        <span>Task</span>
        <span className="roll-num">Runs</span>
        <span className="roll-num">Turns</span>
        <span className="roll-num">Tokens</span>
        <span className="roll-num">Cost</span>
      </div>
      {tasks.map((row, i) => (
        <RollRow key={row.issue.id} row={row} own={i === 0} onOpen={onOpen} />
      ))}
    </div>
  );
}

/**
 * The effort strip of a task's Activity. On a parent whose family has a run it
 * adds a With sub-tasks | This task only switch, and with sub-tasks a table of
 * what each task took.
 */
export default function EffortRoll({
  issue,
  mode,
  onMode,
  onOpen,
}: {
  issue: Issue;
  mode: RollMode;
  onMode: (mode: RollMode) => void;
  /** Opens a sub-task from its row. */
  onOpen: (id: string) => void;
}) {
  const roll = familyRan(issue);
  const stats = shownStats(issue, mode);
  const subCount = issue.subTasks?.length ?? 0;
  return (
    <>
      {roll ? (
        <div className="roll-switch">
          <span className="dim">
            {mode === "all" ? `Effort across ${issue.key} and its ${plural(subCount, "sub-task")}` : `Effort on ${issue.key} only`}
          </span>
          <Seg<RollMode>
            small
            label="What the effort covers"
            value={mode}
            onChange={onMode}
            options={[
              { value: "all", label: "With sub-tasks" },
              { value: "this", label: "This task only" },
            ]}
          />
        </div>
      ) : null}
      {stats ? <EffortStats stats={stats} /> : null}
      {roll && mode === "all" && issue.effort ? <RollTable tasks={issue.effort.tasks} onOpen={onOpen} /> : null}
    </>
  );
}
